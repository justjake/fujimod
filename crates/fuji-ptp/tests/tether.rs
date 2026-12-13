#[path = "tether/autofocus.rs"]
mod autofocus;
#[path = "tether/delivery.rs"]
mod delivery;
#[path = "tether/depth_of_field.rs"]
mod depth_of_field;
#[path = "tether/manual_focus.rs"]
mod manual_focus;
#[path = "tether/paced.rs"]
mod paced;
#[path = "tether/preview.rs"]
mod preview;
#[path = "tether/recording.rs"]
mod recording;

use fujimod_fuji_ptp::{
    controls::{self, Control},
    tether::{Frame, Tether, Timing},
};
use fujimod_ptp::*;
use futures_lite::future::block_on;
use std::collections::VecDeque;
use std::time::Duration;

struct Exchange {
    op: u16,
    params: Vec<u32>,
    write: Option<Vec<u8>>,
    read: Option<Vec<u8>>,
    code: u16,
}
fn call(op: u16, params: &[u32]) -> Exchange {
    Exchange {
        op,
        params: params.to_vec(),
        write: None,
        read: None,
        code: RESPONSE_OK,
    }
}
fn read(op: u16, params: &[u32], bytes: Vec<u8>) -> Exchange {
    Exchange {
        read: Some(bytes),
        ..call(op, params)
    }
}
fn get(code: u32, value: u16) -> Exchange {
    read(GET_DEVICE_PROP_VALUE, &[code], value.to_le_bytes().to_vec())
}
fn set(code: u32, value: u16) -> Exchange {
    Exchange {
        write: Some(value.to_le_bytes().to_vec()),
        ..call(SET_DEVICE_PROP_VALUE, &[code])
    }
}
fn handles(store: u32, ids: &[u32]) -> Exchange {
    let mut bytes = (ids.len() as u32).to_le_bytes().to_vec();
    for id in ids {
        bytes.extend(id.to_le_bytes());
    }
    read(GET_OBJECT_HANDLES, &[store, 0, 0], bytes)
}
fn info(store: u32, handle: u32) -> Exchange {
    read(
        GET_OBJECT_INFO,
        &[handle],
        ObjectInfo {
            storage: store,
            size: 4,
            filename: "IMG.JPG".into(),
            ..Default::default()
        }
        .encode()
        .unwrap(),
    )
}
struct Camera(VecDeque<Exchange>);
impl TransactionHandler for Camera {
    async fn transact(
        &mut self,
        c: Container<Vec<u8>>,
        data: Option<Vec<u8>>,
    ) -> Result<Vec<Container<Vec<u8>>>> {
        let e = self.0.pop_front().expect("unexpected command");
        assert_eq!(c.code, e.op);
        assert_eq!(
            c.payload,
            e.params
                .into_iter()
                .flat_map(u32::to_le_bytes)
                .collect::<Vec<_>>()
        );
        assert_eq!(data, e.write);
        let mut out = Vec::new();
        if let Some(payload) = e.read {
            out.push(Container {
                kind: ContainerKind::Data,
                transaction: c.transaction,
                code: c.code,
                payload,
            });
        }
        out.push(Container {
            kind: ContainerKind::Response,
            transaction: c.transaction,
            code: e.code,
            payload: vec![],
        });
        Ok(out)
    }
}
fn session(steps: Vec<Exchange>) -> Session<ManagedTransport<Camera>> {
    Session::attached(ManagedTransport::new(Camera(steps.into())), 1)
}
fn timing() -> Timing {
    Timing {
        settle: Duration::ZERO,
        poll: Duration::ZERO,
        attempts: 3,
    }
}
fn capture() -> Exchange {
    call(INITIATE_CAPTURE, &[0, 0])
}
const STILL: u32 = 0x10000001;
const LIVE: u32 = 0x10000002;
#[test]
fn focus_failure_releases_button_and_priority() {
    block_on(async {
        let mut s = session(vec![
            get(0xd16e, 5),
            get(0xd207, 1),
            set(0xd207, 2),
            get(0xd207, 2),
            set(0xd208, 0x200),
            capture(),
            get(0xd209, 1),
            get(0xd209, 3),
            set(0xd208, 4),
            capture(),
            get(0xd207, 2),
            set(0xd207, 1),
            get(0xd207, 1),
        ]);
        let mut tether = Tether::usb(&mut s, timing()).await.unwrap();
        assert!(tether.shoot().await.is_err());
        tether.release().await.unwrap();
        assert!(s.into_inner().into_inner().0.is_empty());
    });
}
#[test]
fn failed_save_keeps_only_copy() {
    block_on(async {
        let mut s = session(vec![
            get(0xd16e, 5),
            get(0xd207, 2),
            handles(STILL, &[22]),
            info(STILL, 22),
            read(GET_OBJECT, &[22], vec![9; 4]),
            get(0xd207, 2),
            set(0xd207, 1),
            get(0xd207, 1),
        ]);
        let mut tether = Tether::usb(&mut s, timing()).await.unwrap();
        assert!(
            tether
                .save(22, |_, _| Err(Error::Transport("disk full".into())))
                .await
                .is_err()
        );
        tether.release().await.unwrap();
        assert!(s.into_inner().into_inner().0.is_empty());
    });
}
#[test]
fn burst_waits_for_file_and_drains_after_persist() {
    block_on(async {
        let mut s = session(vec![
            get(0xd16e, 5),
            get(0xd207, 2),
            handles(STILL, &[]),
            set(0xd208, 0x200),
            capture(),
            get(0xd209, 2),
            set(0xd208, 0x304),
            Exchange {
                code: DEVICE_BUSY,
                ..capture()
            },
            capture(),
            get(0xd209, 2),
            handles(STILL, &[]),
            handles(STILL, &[33]),
            handles(STILL, &[33]),
            info(STILL, 33),
            read(GET_OBJECT, &[33], vec![9; 4]),
            info(STILL, 33),
            call(DELETE_OBJECT, &[33, 0]),
            get(0xd207, 2),
            set(0xd207, 1),
            get(0xd207, 1),
        ]);
        let mut tether = Tether::usb(&mut s, timing()).await.unwrap();
        let mut files = vec![];
        assert_eq!(
            tether
                .sequence(
                    &[Frame::default()],
                    1,
                    || false,
                    |index, info, bytes| {
                        files.push((index, info.filename.clone(), bytes.to_vec()));
                        Ok(())
                    }
                )
                .await
                .unwrap(),
            1
        );
        assert_eq!(files, [(0, "IMG.JPG".into(), vec![9; 4])]);
        tether.release().await.unwrap();
        assert!(s.into_inner().into_inner().0.is_empty());
    });
}
#[test]
fn previews_drain_only_live_store() {
    block_on(async {
        let jpeg = vec![255, 216, 255, 217];
        let mut s = session(vec![
            get(0xd16e, 5),
            get(0xd207, 2),
            call(INITIATE_OPEN_CAPTURE, &[0, 0]),
            handles(LIVE, &[7]),
            info(LIVE, 7),
            read(GET_OBJECT, &[7], jpeg.clone()),
            info(LIVE, 7),
            info(LIVE, 7),
            info(LIVE, 7),
            call(DELETE_OBJECT, &[7, 0]),
            call(TERMINATE_OPEN_CAPTURE, &[0]),
            get(0xd207, 2),
            set(0xd207, 1),
            get(0xd207, 1),
        ]);
        let mut tether = Tether::usb(&mut s, timing()).await.unwrap();
        tether.start_live_view().await.unwrap();
        assert_eq!(tether.preview().await.unwrap(), Some(jpeg));
        tether.release().await.unwrap();
        assert!(s.into_inner().into_inner().0.is_empty());
    });
}
#[test]
fn refuses_wrong_mode_and_detects_ignored_dial_write() {
    block_on(async {
        let mut s = session(vec![
            get(0xd16e, 6),
            read(
                GET_DEVICE_PROP_DESC,
                &[0x5007],
                vec![7, 0x50, 4, 0, 1, 0, 0, 100, 0, 0],
            ),
            set(0x5007, 200),
            get(0x5007, 100),
        ]);
        assert!(Tether::usb(&mut s, timing()).await.is_err());
        assert!(
            controls::change(&mut s, Control::FNumber, &Value::U16(200))
                .await
                .is_err()
        );
        assert!(s.into_inner().into_inner().0.is_empty());
    });
}

#[test]
fn typed_exposure_units_are_exact_and_descriptor_guarded() {
    use controls::{ApertureHundredths, CompensationMilliEv, ShutterMicros};
    assert_eq!(
        ShutterMicros::new(Duration::from_micros(8000))
            .unwrap()
            .value(),
        Value::U32(8000)
    );
    assert!(ShutterMicros::new(Duration::from_nanos(1001)).is_err());
    assert!(ShutterMicros::new(Duration::ZERO).is_err());
    assert!(ShutterMicros::new(Duration::from_micros(u64::from(u32::MAX) + 1)).is_err());
    assert_eq!(
        ApertureHundredths::new(280).unwrap().value(),
        Value::U16(280)
    );
    assert!(ApertureHundredths::new(0).is_err());
    assert_eq!(CompensationMilliEv(-667).value(), Value::I16(-667));
    block_on(async {
        let mut s = session(vec![
            read(
                GET_DEVICE_PROP_DESC,
                &[0x5007],
                vec![7, 0x50, 4, 0, 1, 0, 0, 100, 0, 0],
            ),
            set(0x5007, 280),
            get(0x5007, 280),
        ]);
        assert_eq!(
            controls::aperture(&mut s, ApertureHundredths::new(280).unwrap())
                .await
                .unwrap()
                .support,
            controls::Support::Verified
        );
        assert!(s.into_inner().into_inner().0.is_empty());
    });
}
#[test]
fn missing_descriptor_does_not_claim_property_is_absent() {
    block_on(async {
        let mut s = session(vec![Exchange {
            code: DEVICE_PROP_NOT_SUPPORTED,
            ..call(GET_DEVICE_PROP_DESC, &[0xd001])
        }]);
        assert_eq!(
            controls::Observed::inspect(&mut s, Control::FilmSimulation)
                .await
                .unwrap()
                .support,
            controls::Support::Unknown
        );
    });
}
#[test]
fn ignored_priority_is_detected_before_capture() {
    block_on(async {
        let mut s = session(vec![
            get(0xd16e, 5),
            get(0xd207, 1),
            set(0xd207, 2),
            get(0xd207, 1),
        ]);
        assert!(Tether::usb(&mut s, timing()).await.is_err());
        assert!(s.into_inner().into_inner().0.is_empty());
    });
}
#[test]
fn failed_button_release_remains_retryable_after_camera_priority_restored() {
    block_on(async {
        let mut s = session(vec![
            get(0xd16e, 5),
            get(0xd207, 2),
            set(0xd208, 0x200),
            capture(),
            get(0xd209, 2),
            Exchange {
                code: 0x2002,
                ..set(0xd208, 4)
            },
            get(0xd207, 2),
            set(0xd207, 1),
            get(0xd207, 1),
            set(0xd208, 4),
            capture(),
        ]);
        let mut tether = Tether::usb(&mut s, timing()).await.unwrap();
        assert!(!tether.has_held_button());
        tether.half_press().await.unwrap();
        assert!(tether.has_held_button());
        assert!(tether.release().await.is_err());
        assert!(tether.has_held_button());
        assert!(tether.shoot().await.is_err());
        assert!(tether.pending().await.is_err());
        assert!(tether.start_live_view().await.is_err());
        tether.release().await.unwrap();
        assert!(!tether.has_held_button());
        tether.release().await.unwrap();
        assert!(s.into_inner().into_inner().0.is_empty());
    });
}

fn info_bytes(properties: &[u16]) -> Vec<u8> {
    let mut bytes = vec![0; 8];
    write_string(&mut bytes, "");
    bytes.extend([0; 2]);
    for values in [&[GET_DEVICE_PROP_DESC][..], &[], properties, &[], &[]] {
        bytes.extend((values.len() as u32).to_le_bytes());
        for value in values {
            bytes.extend(value.to_le_bytes());
        }
    }
    bytes.extend([0; 4]);
    bytes
}
fn camera_info(properties: &[u16]) -> DeviceInfo {
    DeviceInfo::parse(&info_bytes(properties)).unwrap()
}

#[test]
fn discover_mixed_descriptors_without_guessing_types_or_repeating_requests() {
    use controls::{Descriptor, visit_descriptors};
    block_on(async {
        let info = camera_info(&[0xd212, 0xd229, 0xd212, 0xd043, 0xd222]);
        let opaque = vec![0x12, 0xd2, 0, 0, 0, 0, 0, 0];
        let mut refused = call(GET_DEVICE_PROP_DESC, &[0xd229]);
        refused.code = 0x2002;
        let mut s = session(vec![
            read(GET_DEVICE_PROP_DESC, &[0xd212], opaque.clone()),
            refused,
            read(
                GET_DEVICE_PROP_DESC,
                &[0xd043],
                vec![0x43, 0xd0, 3, 0, 1, 0, 0, 0xff, 0xff, 0],
            ),
        ]);
        let mut entries = vec![];
        visit_descriptors(&mut s, &info, |code, entry| {
            entries.push((code, entry));
            entries.len() < 3
        })
        .await
        .unwrap();
        assert_eq!(entries[0], (0xd212, Descriptor::Opaque(opaque)));
        assert_eq!(entries[1], (0xd229, Descriptor::Refused(0x2002)));
        assert!(
            matches!(&entries[2],(0xd043, Descriptor::Known(p)) if p.current == Value::I16(-1))
        );
    });
}

#[test]
fn descriptor_walk_stops_on_wrong_property_and_busy() {
    block_on(async {
        let info = camera_info(&[0xd212, 0xd229]);
        let mut busy = call(GET_DEVICE_PROP_DESC, &[0xd212]);
        busy.code = DEVICE_BUSY;
        for first in [busy, read(GET_DEVICE_PROP_DESC, &[0xd212], vec![0, 0])] {
            let mut s = session(vec![first]);
            assert!(
                controls::visit_descriptors(&mut s, &info, |_, _| panic!())
                    .await
                    .is_err()
            );
        }
    });
}

#[test]
fn host_priority_inspection_uses_current_advertisements() {
    block_on(async {
        let mut s = session(vec![
            get(0xd16e, 5),
            get(0xd207, 1),
            set(0xd207, 2),
            get(0xd207, 2),
            read(GET_DEVICE_INFO, &[], info_bytes(&[0xd209])),
            read(
                GET_DEVICE_PROP_DESC,
                &[0xd209],
                vec![9, 0xd2, 4, 0, 0, 0, 0, 2, 0, 0],
            ),
            read(GET_DEVICE_INFO, &[], info_bytes(&[0xd212])),
            read(
                GET_DEVICE_PROP_DESC,
                &[0xd212],
                vec![0x12, 0xd2, 0, 0, 0, 0, 0, 0],
            ),
            get(0xd207, 2),
            set(0xd207, 1),
            get(0xd207, 1),
        ]);
        let mut tether = Tether::usb(&mut s, timing()).await.unwrap();
        let observed = tether
            .inspect(&[Control::Drive, Control::AfStatus])
            .await
            .unwrap();
        assert_eq!(observed[0].support, controls::Support::Unknown);
        assert_eq!(
            observed[1].descriptor.as_ref().unwrap().current,
            Value::U16(2)
        );
        let mut seen = Vec::new();
        tether
            .visit_descriptors(|code, _| {
                seen.push(code);
                true
            })
            .await
            .unwrap();
        assert_eq!(seen, [0xd212]);
        tether.release().await.unwrap();
        assert!(tether.inspect(&[Control::Drive]).await.is_err());
        assert!(s.into_inner().into_inner().0.is_empty());
    });
}

// Drive the production USB container reader. Only the endpoint is scripted.
struct Bulk {
    steps: VecDeque<Exchange>,
    reads: VecDeque<Vec<u8>>,
}
impl Bulk {
    fn push(&mut self, kind: ContainerKind, code: u16, transaction: &[u8], bytes: &[u8]) {
        let mut packet = ((bytes.len() + 12) as u32).to_le_bytes().to_vec();
        packet.extend((kind as u16).to_le_bytes());
        packet.extend(code.to_le_bytes());
        packet.extend(transaction);
        packet.extend(bytes);
        self.reads
            .extend(packet.chunks(1 << 20).map(|chunk| chunk.to_vec()));
    }
}
impl UsbPipe for Bulk {
    fn packet_size(&self) -> usize {
        512
    }
    async fn write(&mut self, data: &[u8]) -> std::result::Result<(), String> {
        assert!(
            self.reads.is_empty(),
            "new command before draining the preceding response"
        );
        let step = self.steps.front_mut().expect("unexpected command");
        assert_eq!(u16::from_le_bytes(data[6..8].try_into().unwrap()), step.op);
        match u16::from_le_bytes(data[4..6].try_into().unwrap()) {
            1 => {
                let params = step
                    .params
                    .iter()
                    .flat_map(|v| v.to_le_bytes())
                    .collect::<Vec<_>>();
                assert_eq!(params, data[12..]);
                if step.write.is_some() {
                    return Ok(());
                }
            }
            2 => assert_eq!(step.write.take().unwrap(), data[12..]),
            _ => panic!("unexpected container"),
        }
        let step = self.steps.pop_front().unwrap();
        if let Some(bytes) = step.read {
            self.push(ContainerKind::Data, step.op, &data[8..12], &bytes);
        }
        // Zero is a test-only transport fault: command reached the camera,
        // but its response was lost before the host could observe completion.
        if step.code != 0 {
            self.push(ContainerKind::Response, step.code, &data[8..12], &[]);
        }
        Ok(())
    }
    async fn read(&mut self, n: usize) -> std::result::Result<Vec<u8>, String> {
        let chunk = self.reads.pop_front().ok_or("response lost")?;
        assert!(chunk.len() <= n);
        Ok(chunk)
    }
}
#[derive(Debug, Clone, Copy, PartialEq)]
enum Outcome {
    Success,
    DiskFull,
    PublishFailed,
    CameraRefused,
    HandleReused,
    WrongSize,
    DeleteResponseLost,
}
struct Destination<'a> {
    received: &'a std::cell::Cell<usize>,
    published: &'a std::cell::Cell<bool>,
    outcome: Outcome,
}
impl fujimod_fuji_ptp::tether::CaptureSink for Destination<'_> {
    fn write(&mut self, bytes: &[u8]) -> Result<()> {
        assert!(bytes.len() <= 1 << 20);
        assert!(bytes.iter().all(|&b| b == 42));
        self.received.set(self.received.get() + bytes.len());
        if self.outcome == Outcome::DiskFull {
            return Err(Error::Transport("disk full".into()));
        }
        Ok(())
    }
    fn finish(self) -> Result<()> {
        if self.outcome == Outcome::PublishFailed {
            return Err(Error::Transport("rename failed".into()));
        }
        assert!(!self.published.replace(true), "publication repeated");
        Ok(())
    }
}
#[test]
fn streaming_capture_only_releases_after_verified_durable_publication() {
    use Outcome::*;
    use std::cell::Cell;
    block_on(async {
        for outcome in [
            Success,
            DiskFull,
            PublishFailed,
            CameraRefused,
            HandleReused,
            WrongSize,
            DeleteResponseLost,
        ] {
            let size = (2 << 20) + 37;
            let object = |store| {
                read(
                    GET_OBJECT_INFO,
                    &[33],
                    ObjectInfo {
                        storage: store,
                        size,
                        filename: "IMG.RAF".into(),
                        ..Default::default()
                    }
                    .encode()
                    .unwrap(),
                )
            };
            let mut steps = vec![
                get(0xd16e, 5),
                get(0xd207, 2),
                handles(STILL, &[]),
                set(0xd208, 0x200),
                capture(),
                get(0xd209, 2),
                set(0xd208, 0x304),
                capture(),
                get(0xd209, 2),
                handles(STILL, &[33]),
                handles(STILL, &[33]),
                object(STILL),
                Exchange {
                    code: if outcome == CameraRefused {
                        0x2002
                    } else {
                        RESPONSE_OK
                    },
                    ..read(
                        GET_OBJECT,
                        &[33],
                        vec![42; size as usize - usize::from(outcome == WrongSize)],
                    )
                },
            ];
            match outcome {
                Success => steps.extend([object(STILL), call(DELETE_OBJECT, &[33, 0])]),
                DeleteResponseLost => steps.extend([
                    object(STILL),
                    Exchange {
                        code: 0,
                        ..call(DELETE_OBJECT, &[33, 0])
                    },
                ]),
                HandleReused => steps.push(object(0x10001)),
                _ => {}
            }
            if outcome != DeleteResponseLost {
                steps.extend([get(0xd207, 2), set(0xd207, 1), get(0xd207, 1)]);
            }
            let pipe = Bulk {
                steps: steps.into(),
                reads: VecDeque::new(),
            };
            let mut s = Session::attached(UsbTransport::new(pipe), 1);
            let mut tether = Tether::usb(&mut s, timing()).await.unwrap();
            let received = Cell::new(0);
            let published = Cell::new(false);
            let saved = tether
                .sequence_streamed(
                    &[Frame::default()],
                    1,
                    || false,
                    |index, info| {
                        assert_eq!(index, 0);
                        assert_eq!(info.filename, "IMG.RAF");
                        Ok(Destination {
                            received: &received,
                            published: &published,
                            outcome,
                        })
                    },
                )
                .await;
            assert_eq!(saved.is_ok(), outcome == Success, "{outcome:?}");
            assert_eq!(
                published.get(),
                matches!(outcome, Success | HandleReused | DeleteResponseLost)
            );
            match outcome {
                WrongSize => assert_eq!(received.get(), 0),
                DiskFull => assert_eq!(received.get(), (1 << 20) - 12),
                _ => assert_eq!(received.get(), size as usize),
            }
            if outcome == DeleteResponseLost {
                // Neither a second capture nor cleanup may reuse the failed
                // session or retry a possibly completed deletion/publication.
                assert!(
                    tether
                        .sequence_streamed(
                            &[Frame::default()],
                            1,
                            || false,
                            |_, _| -> Result<Destination<'_>> { panic!("publication retried") },
                        )
                        .await
                        .is_err()
                );
            }
            assert_eq!(
                tether.release().await.is_err(),
                outcome == DeleteResponseLost
            );
            let pipe = s.into_inner().into_inner();
            assert!(pipe.steps.is_empty());
            assert!(pipe.reads.is_empty());
            if outcome == DeleteResponseLost {
                // A fresh session has no authority to replay the old delete.
                let mut reconnected = session(vec![
                    get(0xd16e, 5),
                    get(0xd207, 2),
                    get(0xd207, 2),
                    set(0xd207, 1),
                    get(0xd207, 1),
                ]);
                let mut tether = Tether::usb(&mut reconnected, timing()).await.unwrap();
                tether.release().await.unwrap();
                assert!(reconnected.into_inner().into_inner().0.is_empty());
            }
        }
    });
}

#[test]
fn read_histogram_while_holding_tether_priority() {
    block_on(async {
        let mut data = vec![0; 4096];
        data[4092..].copy_from_slice(&19u32.to_le_bytes());
        let mut s = session(vec![
            get(0xd16e, 5),
            get(0xd207, 2),
            read(GET_DEVICE_PROP_VALUE, &[0xd22f], data),
            get(0xd207, 1),
        ]);
        let mut t = Tether::usb(&mut s, timing()).await.unwrap();
        assert_eq!(t.histogram().await.unwrap().channels()[3][255], 19);
        t.release().await.unwrap();
        assert!(t.histogram().await.is_err());
        assert!(s.into_inner().into_inner().0.is_empty());
    })
}

#[test]
fn preview_size_checks_descriptor_and_readback() {
    use fujimod_fuji_ptp::tether::LiveViewSize;
    block_on(async {
        for (writable, readback) in [(false, 1), (true, 1), (true, 3)] {
            let mut steps = vec![
                get(0xd16e, 5),
                get(0xd207, 2),
                read(
                    GET_DEVICE_PROP_DESC,
                    &[0xd174],
                    vec![
                        0x74,
                        0xd1,
                        4,
                        0,
                        u8::from(writable),
                        1,
                        0,
                        1,
                        0,
                        2,
                        3,
                        0,
                        1,
                        0,
                        2,
                        0,
                        3,
                        0,
                    ],
                ),
            ];
            if writable {
                steps.extend([set(0xd174, 3), get(0xd174, readback)]);
            }
            let mut s = session(steps);
            let mut tether = Tether::usb(&mut s, timing()).await.unwrap();
            assert_eq!(
                tether.set_live_view_size(LiveViewSize::Qvga).await.is_ok(),
                writable && readback == 3
            );
            assert!(s.into_inner().into_inner().0.is_empty());
        }
    });
}

#[test]
fn release_reports_button_and_priority_failures_together() {
    block_on(async {
        let mut s = session(vec![
            get(0xd16e, 5),
            get(0xd207, 2),
            set(0xd208, 0x200),
            capture(),
            get(0xd209, 2),
            Exchange {
                code: 0x2002,
                ..set(0xd208, 4)
            },
            get(0xd207, 2),
            Exchange {
                code: 0x2005,
                ..set(0xd207, 1)
            },
        ]);
        let mut tether = Tether::usb(&mut s, timing()).await.unwrap();
        tether.half_press().await.unwrap();
        let error = tether.release().await.unwrap_err();
        assert!(error.shutter.is_some());
        assert!(error.preview.is_none());
        assert!(error.priority.is_some());
        assert!(tether.has_held_button());
        assert!(s.into_inner().into_inner().0.is_empty());
    });
}

#[test]
fn refused_live_view_start_does_not_terminate_an_unowned_preview() {
    block_on(async {
        for retry in [false, true] {
            let mut steps = vec![
                get(0xd16e, 5),
                get(0xd207, 2),
                Exchange {
                    code: DEVICE_BUSY,
                    ..call(INITIATE_OPEN_CAPTURE, &[0, 0])
                },
            ];
            if retry {
                steps.extend([
                    call(INITIATE_OPEN_CAPTURE, &[0, 0]),
                    call(TERMINATE_OPEN_CAPTURE, &[0]),
                ]);
            }
            steps.push(get(0xd207, 1));
            let mut s = session(steps);
            let mut tether = Tether::usb(&mut s, timing()).await.unwrap();
            assert!(matches!(
                tether.start_live_view().await,
                Err(Error::Response {
                    code: DEVICE_BUSY,
                    ..
                })
            ));
            if retry {
                tether.start_live_view().await.unwrap();
            }
            tether.release().await.unwrap();
            assert!(s.into_inner().into_inner().0.is_empty());
        }
    });
}

#[test]
fn refused_live_view_stop_leaves_cleanup_retryable() {
    block_on(async {
        let mut s = session(vec![
            get(0xd16e, 5),
            get(0xd207, 2),
            call(INITIATE_OPEN_CAPTURE, &[0, 0]),
            Exchange {
                code: DEVICE_BUSY,
                ..call(TERMINATE_OPEN_CAPTURE, &[0])
            },
            call(TERMINATE_OPEN_CAPTURE, &[0]),
            get(0xd207, 1),
        ]);
        let mut tether = Tether::usb(&mut s, timing()).await.unwrap();
        tether.start_live_view().await.unwrap();
        assert!(tether.stop_live_view().await.is_err());
        assert!(tether.start_live_view().await.is_err());
        assert!(tether.preview().await.is_err());
        tether.release().await.unwrap();
        assert!(s.into_inner().into_inner().0.is_empty());
    });
}

struct InterruptedCapture {
    inner: ManagedTransport<Camera>,
    interrupt: u16,
    pending: bool,
}
impl Transport for InterruptedCapture {
    async fn send(&mut self, c: Container<&[u8]>) -> Result<()> {
        assert!(!self.pending, "unfinished session sent another command");
        let interrupt = c.kind == ContainerKind::Command && c.code == self.interrupt;
        self.inner.send(c).await?;
        self.pending = interrupt;
        Ok(())
    }
    async fn receive(&mut self) -> Result<Container<Vec<u8>>> {
        // ManagedTransport submits on receive. Let the camera accept the
        // command before withholding its reply from the session.
        let reply = self.inner.receive().await?;
        if self.pending {
            assert_eq!(reply.kind, ContainerKind::Response);
            assert_eq!(reply.code, RESPONSE_OK);
            std::future::pending::<()>().await;
        }
        Ok(reply)
    }
}
#[test]
fn dropped_live_view_start_or_stop_reports_unresolved_preview_cleanup() {
    block_on(async {
        for interrupt in [INITIATE_OPEN_CAPTURE, TERMINATE_OPEN_CAPTURE] {
            let mut steps = vec![
                get(0xd16e, 5),
                get(0xd207, 2),
                call(INITIATE_OPEN_CAPTURE, &[0, 0]),
            ];
            if interrupt == TERMINATE_OPEN_CAPTURE {
                steps.push(call(TERMINATE_OPEN_CAPTURE, &[0]));
            }
            let mut session = Session::attached(
                InterruptedCapture {
                    inner: ManagedTransport::new(Camera(steps.into())),
                    interrupt,
                    pending: false,
                },
                1,
            );
            let mut tether = Tether::usb(&mut session, timing()).await.unwrap();
            if interrupt == TERMINATE_OPEN_CAPTURE {
                tether.start_live_view().await.unwrap();
                assert!(
                    futures_lite::future::poll_once(tether.stop_live_view())
                        .await
                        .is_none()
                );
            } else {
                assert!(
                    futures_lite::future::poll_once(tether.start_live_view())
                        .await
                        .is_none()
                );
            }
            assert!(tether.start_live_view().await.is_err());
            assert!(tether.preview().await.is_err());
            assert!(tether.stop_live_view().await.is_err());
            let errors = tether.release().await.unwrap_err();
            assert!(errors.preview.is_some());
            assert!(errors.priority.is_some());
            assert!(tether.release().await.unwrap_err().preview.is_some());
            let transport = session.into_inner();
            assert!(transport.pending);
            assert!(transport.inner.into_inner().0.is_empty());
        }
    });
}

#[test]
fn failed_acquisition_readback_only_restores_observed_host_priority() {
    block_on(async {
        for observed in [1, 2, 3] {
            let mut steps = vec![
                get(0xd16e, 5),
                get(0xd207, 1),
                set(0xd207, 2),
                Exchange {
                    code: DEVICE_BUSY,
                    ..call(GET_DEVICE_PROP_VALUE, &[0xd207])
                },
                get(0xd207, observed),
            ];
            if observed == 2 {
                steps.extend([set(0xd207, 1), get(0xd207, 1)]);
            }
            let mut s = session(steps);
            assert!(Tether::usb(&mut s, timing()).await.is_err());
            assert!(s.into_inner().into_inner().0.is_empty());
        }
    });
}

#[test]
fn refused_priority_return_allows_file_recovery_but_no_new_capture() {
    block_on(async {
        let mut s = session(vec![
            get(0xd16e, 5),
            get(0xd207, 2),
            get(0xd207, 2),
            Exchange {
                code: DEVICE_BUSY,
                ..set(0xd207, 1)
            },
            handles(STILL, &[33]),
            handles(STILL, &[33]),
            info(STILL, 33),
            read(GET_OBJECT, &[33], vec![42; 4]),
            info(STILL, 33),
            call(DELETE_OBJECT, &[33, 0]),
            get(0xd207, 2),
            set(0xd207, 1),
            get(0xd207, 1),
        ]);
        let mut tether = Tether::usb(&mut s, timing()).await.unwrap();
        assert!(tether.release().await.unwrap_err().priority.is_some());
        assert!(tether.half_press().await.is_err());
        assert!(tether.change(Control::Drive, &Value::U16(1)).await.is_err());
        assert_eq!(tether.pending().await.unwrap(), [33]);
        tether
            .save(33, |_, data| {
                assert_eq!(data, [42; 4]);
                Ok(())
            })
            .await
            .unwrap();
        tether.release().await.unwrap();
        tether.release().await.unwrap();
        assert!(s.into_inner().into_inner().0.is_empty());
    });
}
