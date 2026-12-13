use super::*;
use fujimod_fuji_ptp::tether::PreviewLimits;

fn limits() -> PreviewLimits {
    PreviewLimits {
        max_handles: 2,
        max_frame_bytes: 64,
    }
}

fn two_previews() -> Vec<Exchange> {
    vec![
        get(0xd16e, 5),
        get(0xd207, 2),
        call(INITIATE_OPEN_CAPTURE, &[0, 0]),
        handles(LIVE, &[7, 8]),
        info(LIVE, 7),
        info(LIVE, 8),
        read(GET_OBJECT, &[8], vec![255, 216, 255, 217]),
        info(LIVE, 8),
    ]
}

#[test]
fn pending_still_survives_partial_preview_release_and_retry() {
    block_on(async {
        for busy in [false, true] {
            let mut steps = two_previews();
            steps.extend([
                handles(STILL, &[33]),
                info(LIVE, 7),
                info(LIVE, 8),
                info(LIVE, 7),
                call(DELETE_OBJECT, &[7, 0]),
            ]);
            if busy {
                steps.extend([
                    info(LIVE, 8),
                    Exchange {
                        code: DEVICE_BUSY,
                        ..call(DELETE_OBJECT, &[8, 0])
                    },
                ]);
            }
            steps.extend([
                handles(STILL, &[33]),
                info(LIVE, 8),
                info(LIVE, 8),
                call(DELETE_OBJECT, &[8, 0]),
                call(TERMINATE_OPEN_CAPTURE, &[0]),
                handles(STILL, &[33]),
                info(STILL, 33),
                read(GET_OBJECT, &[33], vec![42; 4]),
                info(STILL, 33),
                call(DELETE_OBJECT, &[33, 0]),
                get(0xd207, 1),
            ]);
            let mut s = session(steps);
            let mut t = Tether::usb(&mut s, timing()).await.unwrap();
            t.start_live_view().await.unwrap();
            let mut frame = t
                .preview_frame_buffered(limits(), || false)
                .await
                .unwrap()
                .unwrap();
            assert_eq!(frame.pending_releases(), 2);
            assert_eq!(t.pending().await.unwrap(), [33]);
            let mut polls = 0;
            let result = t
                .release_preview(&mut frame, || {
                    polls += 1;
                    !busy && polls == 5 // Before rechecking the second identity.
                })
                .await;
            assert!(result.is_err());
            assert_eq!(frame.pending_releases(), 1);
            assert_eq!(t.pending().await.unwrap(), [33]);
            // Local preflight failures perform no I/O and leave the token usable.
            assert!(t.preview_frame_buffered(limits(), || true).await.is_err());
            assert!(
                t.preview_frame_buffered(
                    PreviewLimits {
                        max_handles: 0,
                        ..limits()
                    },
                    || false
                )
                .await
                .is_err()
            );
            t.release_preview(&mut frame, || false).await.unwrap();
            assert_eq!(frame.pending_releases(), 0);
            t.stop_live_view().await.unwrap();
            t.save(33, |_, data| {
                assert_eq!(data, [42; 4]);
                Ok(())
            })
            .await
            .unwrap();
            t.release().await.unwrap();
            assert!(s.into_inner().into_inner().0.is_empty());
        }
    });
}

#[test]
fn observed_handle_reuse_or_disappearance_permanently_revokes_release() {
    block_on(async {
        for missing in [false, true] {
            let mut steps = two_previews();
            steps.push(info(LIVE, 7));
            if missing {
                steps.extend([
                    info(LIVE, 8),
                    info(LIVE, 7),
                    Exchange {
                        code: INVALID_OBJECT_HANDLE,
                        ..call(DELETE_OBJECT, &[7, 0])
                    },
                ]);
            } else {
                // The last handle changed stores. Preflight must protect the first too.
                steps.push(info(STILL, 8));
            }
            steps.extend([
                handles(STILL, &[8]),
                call(TERMINATE_OPEN_CAPTURE, &[0]),
                get(0xd207, 1),
            ]);
            let mut s = session(steps);
            let mut t = Tether::usb(&mut s, timing()).await.unwrap();
            t.start_live_view().await.unwrap();
            let mut frame = t
                .preview_frame_buffered(limits(), || false)
                .await
                .unwrap()
                .unwrap();
            assert!(t.release_preview(&mut frame, || false).await.is_err());
            assert_eq!(frame.pending_releases(), 2);
            assert!(t.release_preview(&mut frame, || false).await.is_err());
            assert_eq!(t.pending().await.unwrap(), [8]);
            t.release().await.unwrap();
            assert!(s.into_inner().into_inner().0.is_empty());
        }
    });
}

#[test]
fn buffered_preview_rejects_trailing_handles_folders_and_wrong_jpeg_length() {
    block_on(async {
        for case in 0..3 {
            let mut steps = two_previews();
            steps.truncate(3);
            let mut list = handles(LIVE, &[7]);
            if case == 0 {
                list.read.as_mut().unwrap().push(0);
            }
            steps.push(list);
            if case == 1 {
                steps.push(read(
                    GET_OBJECT_INFO,
                    &[7],
                    ObjectInfo {
                        storage: LIVE,
                        format: 0x3001,
                        size: 4,
                        ..Default::default()
                    }
                    .encode()
                    .unwrap(),
                ));
            } else if case == 2 {
                steps.extend([
                    info(LIVE, 7),
                    read(GET_OBJECT, &[7], vec![255, 216, 0, 255, 217]),
                ]);
            }
            steps.extend([call(TERMINATE_OPEN_CAPTURE, &[0]), get(0xd207, 1)]);
            let mut s = session(steps);
            let mut t = Tether::usb(&mut s, timing()).await.unwrap();
            t.start_live_view().await.unwrap();
            assert!(t.preview().await.is_err());
            t.release().await.unwrap();
            assert!(s.into_inner().into_inner().0.is_empty());
        }
    });
}
