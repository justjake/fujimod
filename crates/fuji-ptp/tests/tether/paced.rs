use super::*;
use fujimod_fuji_ptp::tether::PacedOutcome;
use std::cell::Cell;

struct Permit<'a> {
    active: &'a Cell<bool>,
    index: usize,
    opened: usize,
}
impl Drop for Permit<'_> {
    fn drop(&mut self) {
        assert!(self.active.replace(false));
    }
}

fn camera(pairs: usize, last: Outcome) -> Session<UsbTransport<Bulk>> {
    let mut steps = vec![get(0xd16e, 5), get(0xd207, 2)];
    for index in 0..pairs {
        steps.extend([
            handles(STILL, &[]),
            set(0xd208, 0x200),
            capture(),
            get(0xd209, 2),
            set(0xd208, 0x304),
            capture(),
            get(0xd209, 2),
            handles(STILL, &[33, 34]),
        ]);
        // Reuse both handles once their previous deletions were confirmed.
        for (handle, ext) in [(33, "RAF"), (34, "JPG")] {
            let object = || {
                read(
                    GET_OBJECT_INFO,
                    &[handle],
                    ObjectInfo {
                        storage: STILL,
                        size: 4,
                        filename: format!("IMG{index}.{ext}"),
                        ..Default::default()
                    }
                    .encode()
                    .unwrap(),
                )
            };
            let outcome = if index + 1 == pairs && handle == 34 {
                last
            } else {
                Outcome::Success
            };
            steps.extend([
                handles(STILL, if handle == 33 { &[33, 34] } else { &[34] }),
                object(),
                read(GET_OBJECT, &[handle], vec![42; 4]),
            ]);
            if outcome == Outcome::PublishFailed {
                continue;
            }
            steps.push(object());
            let mut deletion = call(DELETE_OBJECT, &[handle, 0]);
            deletion.code = match outcome {
                Outcome::CameraRefused => DEVICE_BUSY,
                Outcome::DeleteResponseLost => 0,
                _ => RESPONSE_OK,
            };
            steps.push(deletion);
        }
    }
    if matches!(last, Outcome::CameraRefused | Outcome::PublishFailed) {
        steps.push(handles(STILL, &[34]));
    }
    if last != Outcome::DeleteResponseLost {
        steps.extend([get(0xd207, 2), set(0xd207, 1), get(0xd207, 1)]);
    }
    Session::attached(
        UsbTransport::new(Bulk {
            steps: steps.into(),
            reads: VecDeque::new(),
        }),
        1,
    )
}

fn drained(session: Session<UsbTransport<Bulk>>) {
    let pipe = session.into_inner().into_inner();
    assert!(pipe.steps.is_empty() && pipe.reads.is_empty());
}

#[test]
fn repeated_pairs_wait_for_capacity_and_release_one_permit_per_exposure() {
    block_on(async {
        const FRAMES: usize = 32;
        for full in [false, true] {
            let mut session = camera(FRAMES, Outcome::Success);
            let mut t = Tether::usb(&mut session, timing()).await.unwrap();
            let active = Cell::new(false);
            let files = vec![(Cell::new(0), Cell::new(false)); 2 * FRAMES];
            let mut requests = 0usize;
            let outcome = t
                .capture_paced(
                    FRAMES + usize::from(full),
                    2,
                    || false,
                    |index| {
                        assert!(!active.get());
                        assert_eq!(index, requests / 3);
                        requests += 1;
                        if !requests.is_multiple_of(3) || index == FRAMES {
                            return Ok(None);
                        }
                        active.set(true);
                        Ok(Some(Permit {
                            active: &active,
                            index,
                            opened: 0,
                        }))
                    },
                    |permit, info| {
                        assert!(active.get());
                        let extension = ["RAF", "JPG"][permit.opened];
                        assert_eq!(info.filename, format!("IMG{}.{extension}", permit.index));
                        let file = &files[permit.index * 2 + permit.opened];
                        permit.opened += 1;
                        Ok(Destination {
                            received: &file.0,
                            published: &file.1,
                            outcome: Outcome::Success,
                        })
                    },
                )
                .await
                .unwrap();
            assert_eq!(
                outcome,
                if full {
                    PacedOutcome::Backpressure(FRAMES)
                } else {
                    PacedOutcome::Complete(FRAMES)
                }
            );
            assert_eq!(requests, (FRAMES + usize::from(full)) * 3);
            assert!(
                files
                    .iter()
                    .all(|(bytes, published)| bytes.get() == 4 && published.get())
            );
            assert!(!active.get());
            t.release().await.unwrap();
            drained(session);
        }
    });
}

#[test]
fn blocked_or_canceled_reservations_never_touch_the_shutter() {
    block_on(async {
        for acquired in [false, true] {
            let mut session = camera(0, Outcome::Success);
            let mut t = Tether::usb(&mut session, timing()).await.unwrap();
            let active = Cell::new(false);
            let canceled = Cell::new(false);
            let result = t
                .capture_paced(
                    usize::MAX,
                    1,
                    || canceled.get(),
                    |index| {
                        canceled.set(true);
                        active.set(acquired);
                        Ok(acquired.then(|| Permit {
                            active: &active,
                            index,
                            opened: 0,
                        }))
                    },
                    |_, _| -> Result<Destination<'_>> { panic!("no destination can open") },
                )
                .await
                .unwrap();
            assert_eq!(result, PacedOutcome::Canceled(0));
            assert!(!active.get());
            t.release().await.unwrap();
            drained(session);
        }
    });
}

#[test]
fn cancellation_or_failure_between_files_reports_only_confirmed_progress() {
    block_on(async {
        for last in [
            Outcome::Success,
            Outcome::PublishFailed,
            Outcome::CameraRefused,
            Outcome::DeleteResponseLost,
        ] {
            let mut session = camera(2, last);
            let mut t = Tether::usb(&mut session, timing()).await.unwrap();
            let active = Cell::new(false);
            let files = vec![(Cell::new(0), Cell::new(false)); 4];
            let result = t
                .capture_paced(
                    3,
                    2,
                    || files[2].1.get(),
                    |index| {
                        assert!(!active.replace(true));
                        Ok(Some(Permit {
                            active: &active,
                            index,
                            opened: 0,
                        }))
                    },
                    |permit, _| {
                        let i = permit.index * 2 + permit.opened;
                        permit.opened += 1;
                        Ok(Destination {
                            received: &files[i].0,
                            published: &files[i].1,
                            outcome: if i == 3 { last } else { Outcome::Success },
                        })
                    },
                )
                .await;
            assert!(!active.get());
            if last == Outcome::Success {
                assert_eq!(result.unwrap(), PacedOutcome::Canceled(2));
            } else {
                let failed = result.unwrap_err();
                assert_eq!(failed.completed_frames, 1);
                assert_eq!(failed.released_files, 3);
                assert_eq!(
                    failed.published_files,
                    if last == Outcome::PublishFailed { 3 } else { 4 }
                );
                if last == Outcome::CameraRefused {
                    assert!(matches!(
                        failed.cause,
                        Error::Response {
                            operation: DELETE_OBJECT,
                            code: DEVICE_BUSY
                        }
                    ));
                }
                if last != Outcome::DeleteResponseLost {
                    assert_eq!(t.pending().await.unwrap(), [34]);
                }
            }
            assert_eq!(
                t.release().await.is_err(),
                last == Outcome::DeleteResponseLost
            );
            drained(session);
        }
    });
}
