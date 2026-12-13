use super::*;
use std::cell::Cell;

fn first_shot() -> Vec<Exchange> {
    vec![
        get(0xd16e, 5),
        get(0xd207, 2),
        handles(STILL, &[]),
        set(0xd208, 0x200),
        capture(),
        get(0xd209, 2),
        set(0xd208, 0x304),
        capture(),
        get(0xd209, 2),
    ]
}

#[test]
fn late_file_between_exposures_stays_pending_without_another_shot() {
    block_on(async {
        let mut steps = first_shot();
        steps.extend([
            handles(STILL, &[33]),
            handles(STILL, &[33]),
            info(STILL, 33),
            read(GET_OBJECT, &[33], vec![42; 4]),
            info(STILL, 33),
            call(DELETE_OBJECT, &[33, 0]),
            handles(STILL, &[34]),
            get(0xd207, 1),
        ]);
        let mut s = session(steps);
        let mut t = Tether::usb(&mut s, timing()).await.unwrap();
        let mut saved = vec![];
        let error = t
            .sequence(
                &[Frame::default(), Frame::default()],
                1,
                || false,
                |index, _, _| {
                    saved.push(index);
                    Ok(())
                },
            )
            .await
            .unwrap_err();
        assert!(error.to_string().contains("before frame 1"));
        assert_eq!(saved, [0]);
        t.release().await.unwrap();
        assert!(s.into_inner().into_inner().0.is_empty());
    });
}

#[test]
fn malformed_pair_is_rejected_before_the_first_download() {
    block_on(async {
        let mut trailing = handles(STILL, &[33, 34]);
        trailing.read.as_mut().unwrap().push(0);
        for invalid in [
            handles(STILL, &[33, 33]),
            handles(STILL, &[33, 0]),
            handles(STILL, &[33, u32::MAX]),
            trailing,
        ] {
            let mut steps = first_shot();
            steps.extend([invalid, get(0xd207, 1)]);
            let mut s = session(steps);
            let mut t = Tether::usb(&mut s, timing()).await.unwrap();
            assert!(
                t.sequence(
                    &[Frame::default()],
                    2,
                    || false,
                    |_, _, _| panic!("unexpected publication")
                )
                .await
                .is_err()
            );
            t.release().await.unwrap();
            assert!(s.into_inner().into_inner().0.is_empty());
        }
    });
}

#[test]
fn associations_cannot_be_saved_or_deleted_as_stills() {
    block_on(async {
        for (format, association_type) in [(0x3001, 0), (0x3801, 1)] {
            let data = ObjectInfo {
                storage: STILL,
                size: 4,
                format,
                association_type,
                ..Default::default()
            }
            .encode()
            .unwrap();
            let mut s = session(vec![
                get(0xd16e, 5),
                get(0xd207, 2),
                handles(STILL, &[33]),
                read(GET_OBJECT_INFO, &[33], data),
                get(0xd207, 1),
            ]);
            let mut t = Tether::usb(&mut s, timing()).await.unwrap();
            assert!(
                t.save(33, |_, _| panic!("unexpected publication"))
                    .await
                    .is_err()
            );
            t.release().await.unwrap();
            assert!(s.into_inner().into_inner().0.is_empty());
        }
    });
}

#[test]
fn raw_and_jpeg_drain_before_cancellation_or_stop_after_local_failure() {
    block_on(async {
        for outcome in [Outcome::Success, Outcome::DiskFull, Outcome::PublishFailed] {
            let mut steps = first_shot();
            let jpeg_size = (1 << 20) + 73;
            for (handle, name, size) in [(33, "IMG.RAF", 21), (34, "IMG.JPG", jpeg_size)] {
                let object = || {
                    read(
                        GET_OBJECT_INFO,
                        &[handle],
                        ObjectInfo {
                            storage: STILL,
                            size,
                            filename: name.into(),
                            ..Default::default()
                        }
                        .encode()
                        .unwrap(),
                    )
                };
                // The JPEG becomes available on the second poll.
                steps.extend([
                    handles(STILL, &[handle]),
                    handles(STILL, &[handle]),
                    object(),
                    read(GET_OBJECT, &[handle], vec![42; size as usize]),
                ]);
                if handle == 33 || outcome == Outcome::Success {
                    steps.extend([object(), call(DELETE_OBJECT, &[handle, 0])]);
                }
            }
            steps.extend([get(0xd207, 2), set(0xd207, 1), get(0xd207, 1)]);
            let pipe = Bulk {
                steps: steps.into(),
                reads: VecDeque::new(),
            };
            let mut s = Session::attached(UsbTransport::new(pipe), 1);
            let mut t = Tether::usb(&mut s, timing()).await.unwrap();
            let raw = (Cell::new(0), Cell::new(false));
            let jpeg = (Cell::new(0), Cell::new(false));
            let result = t
                .sequence_streamed(
                    &[Frame::default(), Frame::default()],
                    2,
                    || raw.1.get(),
                    |index, info| {
                        assert_eq!(index, 0);
                        let (file, outcome) = match info.filename.as_str() {
                            "IMG.RAF" => (&raw, Outcome::Success),
                            "IMG.JPG" => (&jpeg, outcome),
                            _ => panic!("unexpected object"),
                        };
                        Ok(Destination {
                            received: &file.0,
                            published: &file.1,
                            outcome,
                        })
                    },
                )
                .await;
            assert!(raw.1.get());
            assert_eq!(raw.0.get(), 21);
            assert_eq!(jpeg.1.get(), outcome == Outcome::Success);
            assert_eq!(
                jpeg.0.get(),
                if outcome == Outcome::DiskFull {
                    (1 << 20) - 12
                } else {
                    jpeg_size as usize
                }
            );
            if outcome == Outcome::Success {
                assert_eq!(result.unwrap(), 1);
            } else {
                assert!(matches!(result, Err(Error::Transport(_))));
            }
            t.release().await.unwrap();
            let pipe = s.into_inner().into_inner();
            assert!(pipe.steps.is_empty() && pipe.reads.is_empty());
        }
    });
}

#[test]
fn cancellation_after_focus_releases_without_exposing_and_keeps_failed_cleanup_retryable() {
    block_on(async {
        for refused in [false, true] {
            let mut steps = vec![
                get(0xd16e, 5),
                get(0xd207, 2),
                handles(STILL, &[]),
                set(0xd208, 0x200),
                capture(),
                get(0xd209, 1),
                get(0xd209, 2),
            ];
            if refused {
                steps.push(Exchange {
                    code: DEVICE_PROP_NOT_SUPPORTED,
                    ..set(0xd208, 4)
                });
            }
            steps.extend([set(0xd208, 4), capture(), get(0xd207, 1)]);
            let mut s = session(steps);
            let mut t = Tether::usb(&mut s, timing()).await.unwrap();
            let mut checks = 0;
            let result = t
                .sequence(
                    &[Frame::default()],
                    1,
                    || {
                        checks += 1;
                        checks == 3
                    },
                    |_, _, _| panic!("canceled before exposure"),
                )
                .await;
            if refused {
                assert!(matches!(
                    result,
                    Err(Error::Response {
                        code: DEVICE_PROP_NOT_SUPPORTED,
                        ..
                    })
                ));
            } else {
                assert_eq!(result.unwrap(), 0);
            }
            t.release().await.unwrap();
            assert!(s.into_inner().into_inner().0.is_empty());
        }
    });
}

mod wireless {
    use super::*;
    use futures_lite::io::{AsyncRead, AsyncWrite, Cursor};
    use std::{
        io,
        pin::Pin,
        task::{Context, Poll},
    };

    struct Socket {
        incoming: Cursor<Vec<u8>>,
        sent: Vec<u8>,
    }
    impl AsyncRead for Socket {
        fn poll_read(
            mut self: Pin<&mut Self>,
            cx: &mut Context<'_>,
            bytes: &mut [u8],
        ) -> Poll<io::Result<usize>> {
            assert!(bytes.len() <= 64 * 1024);
            Pin::new(&mut self.incoming).poll_read(cx, bytes)
        }
    }
    impl AsyncWrite for Socket {
        fn poll_write(
            mut self: Pin<&mut Self>,
            _: &mut Context<'_>,
            bytes: &[u8],
        ) -> Poll<io::Result<usize>> {
            self.sent.extend_from_slice(bytes);
            Poll::Ready(Ok(bytes.len()))
        }
        fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
            Poll::Ready(Ok(()))
        }
        fn poll_close(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
            Poll::Ready(Ok(()))
        }
    }

    #[test]
    fn mismatched_payload_only_drains_within_the_recovery_budget() {
        block_on(async {
            // ObjectInfo declares four bytes. Never write or publish the file.
            enum Drain {
                Complete,
                OverBudget,
                LostPayload,
                LostResponse,
            }
            for (length, drain) in [
                (0, Drain::Complete),
                (4 + 65536, Drain::Complete),
                (4 + 65537, Drain::OverBudget),
                (4 + 65536, Drain::LostPayload),
                (4 + 65536, Drain::LostResponse),
            ] {
                let recover = matches!(drain, Drain::Complete);
                let mut steps = vec![
                    read(GET_DEVICE_INFO, &[], info_bytes(&[0xd207, 0xd208])),
                    get(0xd207, 2),
                    handles(STILL, &[33]),
                    info(STILL, 33),
                    read(GET_OBJECT, &[33], vec![42; length]),
                ];
                if recover {
                    steps.extend([
                        handles(STILL, &[33]),
                        get(0xd207, 2),
                        set(0xd207, 1),
                        get(0xd207, 1),
                    ]);
                }
                let mut wire = Bulk {
                    steps: VecDeque::new(),
                    reads: VecDeque::new(),
                };
                let mut expected = vec![];
                for (index, step) in steps.into_iter().enumerate() {
                    let tx = (index as u32 + 1).to_le_bytes();
                    expected.push((ContainerKind::Command as u16, step.op));
                    if step.write.is_some() {
                        expected.push((ContainerKind::Data as u16, step.op));
                    }
                    if let Some(bytes) = step.read {
                        wire.push(ContainerKind::Data, step.op, &tx, &bytes);
                    }
                    wire.push(ContainerKind::Response, RESPONSE_OK, &tx, &[]);
                }
                let mut incoming: Vec<_> = wire.reads.into_iter().flatten().collect();
                // Cut the last byte of the data phase or the response header.
                // Both failures occur after draining a full 64 KiB chunk.
                match drain {
                    Drain::LostPayload => incoming.truncate(incoming.len() - 12 - 1),
                    Drain::LostResponse => incoming.truncate(incoming.len() - 1),
                    _ => {}
                }
                let socket = Socket {
                    incoming: Cursor::new(incoming),
                    sent: vec![],
                };
                let mut session = Session::attached(StreamTransport::new(socket), 1);
                let mut tether = Tether::wireless(&mut session, timing()).await.unwrap();
                let received = Cell::new(0);
                let published = Cell::new(false);
                let result = tether
                    .save_streamed(33, |_| {
                        Ok(Destination {
                            received: &received,
                            published: &published,
                            outcome: Outcome::Success,
                        })
                    })
                    .await;
                if matches!(drain, Drain::LostPayload | Drain::LostResponse) {
                    assert!(matches!(result, Err(Error::Transport(_))));
                    assert!(tether.pending().await.is_err());
                } else {
                    assert!(
                        matches!(result, Err(Error::Protocol(message)) if message.contains("capture size"))
                    );
                }
                assert_eq!(received.get(), 0);
                assert!(!published.get());
                if recover {
                    assert_eq!(tether.pending().await.unwrap(), [33]);
                }
                assert_eq!(tether.release().await.is_ok(), recover);
                let socket = session.into_inner().into_inner();
                let remaining =
                    socket.incoming.get_ref().len() - socket.incoming.position() as usize;
                let unread = match drain {
                    Drain::OverBudget => length + 12,
                    _ => 0,
                };
                assert_eq!(remaining, unread);
                let mut sent = socket.sent.as_slice();
                for (kind, op) in expected {
                    let size = u32::from_le_bytes(sent[..4].try_into().unwrap()) as usize;
                    assert_eq!(sent[4..6], kind.to_le_bytes());
                    assert_eq!(sent[6..8], op.to_le_bytes());
                    sent = &sent[size..];
                }
                assert!(sent.is_empty());
            }
        });
    }
}
