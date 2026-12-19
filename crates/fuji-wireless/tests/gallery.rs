#[path = "gallery/batch.rs"]
mod batch;
#[path = "gallery/inspect.rs"]
mod inspect;
#[path = "gallery/metadata.rs"]
mod metadata;
#[path = "gallery/resized.rs"]
mod resized;
#[path = "gallery/resized_batch.rs"]
mod resized_batch;

use fujimod_fuji_wireless::{CLIENT_STATE, EVENTS, OBJECT_COUNT, gallery::*};
use fujimod_ptp::{
    Container, ContainerKind, GET_DEVICE_PROP_VALUE, RESPONSE_OK, SET_DEVICE_PROP_VALUE, Session,
    Transport,
};
use futures_lite::future::block_on;
use std::collections::VecDeque;
struct Step {
    code: u16,
    params: Vec<u32>,
    write: Option<Vec<u8>>,
    reply: Vec<u8>,
}
fn get(prop: u16, reply: Vec<u8>) -> Step {
    Step {
        code: GET_DEVICE_PROP_VALUE,
        params: vec![prop as u32],
        write: None,
        reply,
    }
}
fn set(prop: u16, write: Vec<u8>) -> Step {
    Step {
        code: SET_DEVICE_PROP_VALUE,
        params: vec![prop as u32],
        write: Some(write),
        reply: vec![],
    }
}
struct Script {
    steps: VecDeque<Step>,
    pending: VecDeque<Container<Vec<u8>>>,
    write: Option<Vec<u8>>,
}
impl Script {
    fn new(steps: Vec<Step>) -> Self {
        Self {
            steps: steps.into(),
            pending: VecDeque::new(),
            write: None,
        }
    }
    fn done(self) {
        assert!(self.steps.is_empty());
        assert!(self.pending.is_empty());
        assert!(self.write.is_none());
    }
}
impl Transport for Script {
    async fn send(&mut self, c: Container<&[u8]>) -> fujimod_ptp::Result<()> {
        if c.kind == ContainerKind::Data {
            assert_eq!(self.write.take().unwrap(), c.payload);
            return Ok(());
        }
        let step = self.steps.pop_front().expect("unexpected command");
        assert_eq!(c.code, step.code);
        let params: Vec<u8> = step.params.iter().flat_map(|p| p.to_le_bytes()).collect();
        assert_eq!(c.payload, params);
        self.write = step.write;
        if !step.reply.is_empty() {
            self.pending.push_back(Container {
                kind: ContainerKind::Data,
                code: c.code,
                transaction: c.transaction,
                payload: step.reply,
            });
        }
        self.pending.push_back(Container {
            kind: ContainerKind::Response,
            code: RESPONSE_OK,
            transaction: c.transaction,
            payload: vec![],
        });
        Ok(())
    }
    async fn receive(&mut self) -> fujimod_ptp::Result<Container<Vec<u8>>> {
        Ok(self.pending.pop_front().unwrap())
    }
}
#[test]
fn xapp_handles_are_real_and_bounded() {
    assert_eq!(
        parse_handles(&[2, 0, 0, 0, 4, 0, 0, 16, 9, 0, 0, 32], 2).unwrap(),
        [0x10000004, 0x20000009]
    );
    assert!(parse_handles(&[2, 0, 0, 0, 4, 0, 0, 16], 2).is_err());
    assert!(parse_handles(&[1, 0, 0, 0, 0, 0, 0, 0], 2).is_err());
    assert!(parse_handles(&[255; 4], 100).is_err());
}
#[test]
fn legacy_negotiates_and_lists_positions() {
    block_on(async {
        let script = Script::new(vec![
            set(CLIENT_STATE, 2u16.to_le_bytes().to_vec()),
            get(EVENTS, vec![0, 0]),
            get(0xdf22, 3u32.to_le_bytes().to_vec()),
            set(0xdf22, 3u32.to_le_bytes().to_vec()),
            get(OBJECT_COUNT, 3u32.to_le_bytes().to_vec()),
            get(EVENTS, vec![0, 0]),
        ]);
        let mut s = Session::attached(script, 1);
        let gallery = switch_gallery(&mut s, Profile::Legacy, 10).await.unwrap();
        assert_eq!(gallery.handles, [1, 2, 3]);
        s.into_inner().done();
    });
}
#[test]
fn filters_refresh_real_handles() {
    block_on(async {
        let script = Script::new(vec![
            set(0xd603, vec![0x3c, 0]),
            get(FILTER_COUNT, vec![1, 0, 0, 0]),
            get(FILTER_HANDLES, vec![1, 0, 0, 0, 9, 0, 0, 16]),
        ]);
        let mut s = Session::attached(script, 1);
        let mut gallery = Gallery {
            profile: Profile::XApp,
            sd_card_slot: SdCardSlot::One,
            import: Some(import_metadata()),
            handles: vec![7],
        };
        apply_filter(
            &mut s,
            &mut gallery,
            Filter::StarRating,
            &fujimod_ptp::Value::U16(0x3c),
            10,
        )
        .await
        .unwrap();
        assert_eq!(gallery.handles, [0x10000009]);
        s.into_inner().done();
    });
}
#[test]
fn handle_count_changes_are_errors() {
    block_on(async {
        let mut s = Session::attached(
            Script::new(vec![
                get(FILTER_COUNT, vec![2, 0]),
                get(FILTER_HANDLES, vec![1, 0, 0, 0, 1, 0, 0, 0]),
            ]),
            1,
        );
        assert!(list_handles(&mut s, Profile::XApp, 10).await.is_err());
        s.into_inner().done();
    });
}
#[test]
fn selected_and_automatic_modes_have_distinct_requests() {
    block_on(async {
        let mut s = Session::attached(
            Script::new(vec![
                set(CLIENT_STATE, vec![1, 0]),
                set(CLIENT_STATE, vec![8, 0]),
                set(CLIENT_STATE, vec![21, 0]),
            ]),
            1,
        );
        for mode in [
            SelectionMode::AcceptCameraSelection,
            SelectionMode::RequestCameraSelection,
            SelectionMode::XAppAutomatic,
        ] {
            begin_selection(&mut s, mode).await.unwrap();
        }
        s.into_inner().done();
    });
}
#[test]
fn legacy_resize_is_rejected_before_io() {
    block_on(async {
        let mut s = Session::attached(Script::new(vec![]), 1);
        assert!(
            prepare_download(
                &mut s,
                Profile::Legacy,
                1,
                TransferSize::Resized { rate: 1 }
            )
            .await
            .is_err()
        );
        s.into_inner().done();
    });
}
#[test]
fn empty_sd_card_slot_means_single_slot_but_malformed_values_fail() {
    block_on(async {
        let mut s = Session::attached(
            Script::new(vec![
                get(SD_CARD_SLOT, vec![]),
                get(SD_CARD_SLOT, vec![1, 0, 2]),
            ]),
            1,
        );
        assert_eq!(
            current_sd_card_slot(&mut s).await.unwrap(),
            SdCardSlot::Single
        );
        assert!(current_sd_card_slot(&mut s).await.is_err());
        s.into_inner().done();
    });
}

#[test]
fn sd_card_switch_commits_slot_but_invalidates_old_list_on_error() {
    block_on(async {
        // Missing preview response fails after the camera accepts the new slot.
        struct Failing {
            writes: usize,
        }
        impl Transport for Failing {
            async fn send(&mut self, c: Container<&[u8]>) -> fujimod_ptp::Result<()> {
                if c.kind == ContainerKind::Command {
                    self.writes += 1;
                }
                Ok(())
            }
            async fn receive(&mut self) -> fujimod_ptp::Result<Container<Vec<u8>>> {
                if self.writes > 1 {
                    return Err(fujimod_ptp::Error::Ended);
                }
                Ok(Container {
                    kind: ContainerKind::Response,
                    code: RESPONSE_OK,
                    transaction: 1,
                    payload: vec![],
                })
            }
        }
        let mut s = Session::attached(Failing { writes: 0 }, 1);
        let mut gallery = Gallery {
            profile: Profile::XApp,
            sd_card_slot: SdCardSlot::One,
            import: Some(import_metadata()),
            handles: vec![7],
        };
        assert!(
            switch_sd_card(&mut s, &mut gallery, SdCardSlot::Two, 10)
                .await
                .is_err()
        );
        assert!(gallery.handles.is_empty());
        assert_eq!(gallery.sd_card_slot, SdCardSlot::Two);
    });
}

fn jpeg() -> Vec<u8> {
    // APP1 contains a false EOI, SOS is followed by byte stuffing and restart.
    vec![
        0xff, 0xd8, 0xff, 0xe1, 0, 6, 0xff, 0xd9, 1, 2, 0xff, 0xda, 0, 2, 3, 0xff, 0, 4, 0xff,
        0xd0, 5, 0xff, 0xd9,
    ]
}
#[test]
fn jpeg_eoi_ignores_embedded_thumbnail_and_stuffing() {
    let data = jpeg();
    for len in 0..data.len() {
        assert_eq!(jpeg_end(&data[..len]).unwrap(), None);
    }
    assert_eq!(jpeg_end(&data).unwrap(), Some(data.len()));
    let mut padded = data.clone();
    padded.extend([1, 2, 3]);
    assert_eq!(jpeg_end(&padded).unwrap(), Some(data.len()));
    assert!(jpeg_end(&[0xff, 0xd8, 0xff, 0xe1, 0, 1]).is_err());
}
fn info(size: u32) -> Vec<u8> {
    let mut data = vec![0; 52];
    data[4..6].copy_from_slice(&0x3801u16.to_le_bytes());
    data[8..12].copy_from_slice(&size.to_le_bytes());
    data.extend([0, 0, 0, 0]);
    data
}
fn resize_steps() -> Vec<Step> {
    vec![
        set(0xd22e, vec![2, 0]),
        set(COMPRESS_SMALL, vec![1, 0]),
        set(fujimod_fuji_wireless::CORRECT_FILE_SIZE, vec![1, 0]),
        Step {
            code: fujimod_ptp::GET_OBJECT_INFO,
            params: vec![0x10000009],
            write: None,
            reply: info(1_000_000),
        },
    ]
}
#[test]
fn resized_download_ends_at_real_eoi_and_cleans_up() {
    block_on(async {
        let data = jpeg();
        let mut padded = data.clone();
        padded.extend([0, 0]);
        let mut steps = resize_steps();
        steps.extend([
            Step {
                code: fujimod_ptp::GET_PARTIAL_OBJECT,
                params: vec![0x10000009, 0, 100],
                write: None,
                reply: padded,
            },
            set(COMPRESS_SMALL, vec![2, 0]),
            set(fujimod_fuji_wireless::CORRECT_FILE_SIZE, vec![0, 0]),
        ]);
        let mut s = Session::attached(Script::new(steps), 1);
        assert_eq!(
            download_resized(&mut s, 0x10000009, 2, 1000, 100)
                .await
                .unwrap(),
            data
        );
        s.into_inner().done();
    });
}
#[test]
fn resized_download_failure_still_cleans_up() {
    block_on(async {
        let mut steps = resize_steps();
        steps.extend([
            Step {
                code: fujimod_ptp::GET_PARTIAL_OBJECT,
                params: vec![0x10000009, 0, 100],
                write: None,
                reply: vec![1, 2],
            },
            set(COMPRESS_SMALL, vec![2, 0]),
            set(fujimod_fuji_wireless::CORRECT_FILE_SIZE, vec![0, 0]),
        ]);
        let mut s = Session::attached(Script::new(steps), 1);
        assert!(
            download_resized(&mut s, 0x10000009, 2, 1000, 100)
                .await
                .is_err()
        );
        s.into_inner().done();
    });
}
#[test]
fn negotiation_records_access_and_versions() {
    block_on(async {
        let mut changes = vec![1, 0];
        changes.extend(0xdf00u16.to_le_bytes());
        changes.extend(2u32.to_le_bytes());
        let steps = vec![
            get(EVENTS, vec![1, 0, 0x42, 0xd2, 9, 0, 0, 0]),
            get(EVENTS, changes),
            get(0xdf22, vec![3, 0, 0, 0]),
            get(0xdf24, vec![12, 0, 2, 0]),
            get(0xdf25, vec![5, 0, 0, 0]),
            get(0xdf28, vec![3, 0, 0, 0]),
        ];
        let mut s = Session::attached(Script::new(steps), 1);
        let n = negotiate(&mut s, 2, std::time::Duration::ZERO)
            .await
            .unwrap();
        assert_eq!(n.camera_state, 2);
        assert_eq!(n.profile(), Profile::XApp);
        assert_eq!(n.remote_version, Some(0x2000c));
        assert_eq!(n.xapp_battery.unwrap().fraction(), Some(0.6));
        s.into_inner().done();
    });
}
#[test]
fn stock_x70_reports_no_xapp_revision() {
    block_on(async {
        for xapp in [vec![], vec![1, 2, 3]] {
            let empty = xapp.is_empty();
            let steps = vec![
                get(EVENTS, vec![1, 0, 0, 0xdf, 2, 0, 0, 0]),
                get(0xdf22, vec![3, 0, 0, 0]),
                get(0xdf24, vec![12, 0, 2, 0]),
                get(0xdf25, vec![5, 0, 0, 0]),
                get(0xdf28, xapp),
            ];
            let mut s = Session::attached(Script::new(steps), 1);
            let result = negotiate(&mut s, 1, std::time::Duration::ZERO).await;
            if empty {
                let n = result.unwrap();
                assert_eq!(n.profile(), Profile::LegacyRemote);
                assert_eq!(n.xapp_view_version, None);
            } else {
                assert!(result.is_err());
            }
            s.into_inner().done();
        }
    });
}

#[test]
fn access_timeout_performs_no_mode_writes() {
    block_on(async {
        let mut s = Session::attached(Script::new(vec![get(EVENTS, vec![0, 0])]), 1);
        assert!(
            negotiate(&mut s, 1, std::time::Duration::ZERO)
                .await
                .is_err()
        );
        s.into_inner().done();
    });
}

#[test]
fn original_uses_shared_receipts_and_resets_transfer_flags() {
    use fujimod_fuji_wireless::{CORRECT_FILE_SIZE, PART, Photo, Result, import::Destination};
    struct Target(Vec<u8>);
    impl Destination for Target {
        fn saved(&self, c: &str, p: &Photo) -> bool {
            assert_eq!((c, p.size), ("camera", 4));
            self.0.len() == 4
        }
        async fn resume(&mut self, _: &str, _: &Photo) -> Result<u32> {
            Ok(self.0.len() as u32)
        }
        async fn write(&mut self, at: u32, bytes: &[u8]) -> Result<()> {
            assert_eq!(at as usize, self.0.len());
            self.0.extend_from_slice(bytes);
            Ok(())
        }
        async fn complete(&mut self, _: &str, _: &Photo) -> Result<()> {
            assert_eq!(self.0, [1, 2, 3, 4]);
            Ok(())
        }
    }
    block_on(async {
        let mut target = Target(vec![1, 2]);
        for pending in [true, false] {
            let mut steps = vec![
                set(COMPRESS_SMALL, vec![2, 0]),
                set(CORRECT_FILE_SIZE, vec![1, 0]),
                Step {
                    code: fujimod_ptp::GET_OBJECT_INFO,
                    params: vec![9],
                    write: None,
                    reply: info(4),
                },
            ];
            if pending {
                steps.push(Step {
                    code: fujimod_ptp::GET_PARTIAL_OBJECT,
                    params: vec![9, 0, PART],
                    write: None,
                    reply: vec![1, 2, 3, 4],
                });
            }
            steps.extend([
                set(COMPRESS_SMALL, vec![2, 0]),
                set(CORRECT_FILE_SIZE, vec![0, 0]),
            ]);
            let mut s = Session::attached(Script::new(steps), 1);
            let p = download_original(&mut s, Profile::XApp, 9, "camera", &mut target, |_| true)
                .await
                .unwrap();
            assert_eq!(p.saved, u32::from(pending));
            s.into_inner().done();
        }
    });
}

#[test]
fn remote_shooting_focus_movie_and_preview() {
    use fujimod_fuji_wireless::remote::*;
    let command = |code, params| Step {
        code,
        params,
        write: None,
        reply: vec![],
    };
    let mut descriptors = 0u32.to_le_bytes().to_vec();
    descriptors.extend(14u32.to_le_bytes());
    descriptors.extend([0x0f, 0x50, 4, 0, 1, 100, 0, 200, 0, 0]);
    let mut steps = vec![
        set(CLIENT_STATE, vec![5, 0]),
        get(REMOTE_VERSION, vec![1, 0, 0, 0]),
        set(REMOTE_VERSION, vec![255, 0, 2, 0]),
        Step {
            reply: descriptors.clone(),
            ..command(GET_PROPERTY_DESCRIPTORS, vec![])
        },
        command(0x101c, vec![0, 0]),
        command(0x9026, vec![0x03020d07]),
        command(0x9027, vec![]),
        command(0x100e, vec![0, 0]),
        Step {
            reply: jpeg(),
            ..command(0x9022, vec![])
        },
        command(0x9020, vec![0, 0]),
        command(0x9021, vec![10]),
        command(0x1018, vec![5]),
    ];
    block_on(async {
        let mut s = Session::attached(Script::new(std::mem::take(&mut steps)), 1);
        let view = start_legacy(&mut s).await.unwrap();
        assert_eq!(
            view.properties().unwrap()[0].current,
            fujimod_ptp::Value::U16(200)
        );
        assert!(parse_properties(&descriptors[..descriptors.len() - 1]).is_err());
        assert!(FocusGrid::X_T100.focus(&mut s, 0, 7).await.is_err());
        FocusGrid::X_T100.focus(&mut s, 13, 7).await.unwrap();
        unlock_focus(&mut s).await.unwrap();
        shutter(&mut s).await.unwrap();
        assert_eq!(last_preview(&mut s).await.unwrap(), jpeg());
        let recording = start_movie(&mut s).await.unwrap();
        stop_movie(&mut s, &recording).await.unwrap();
        stop(&mut s, &view).await.unwrap();
        s.into_inner().done()
    })
}
#[test]
fn named_camera_remote_client_encodes_its_local_address() {
    use fujimod_fuji_wireless::Client;
    let ip = [192, 168, 0, 3].into();
    let client = Client::camera_remote("Phone", ip).unwrap();
    assert_eq!(&client.guid[12..], &[3, 0, 168, 192]);
    assert!(Client::camera_remote(&"a".repeat(27), ip).is_err());
    assert!(Client::camera_remote("a\0b", ip).is_err());
}

fn operation(code: u16, params: Vec<u32>, reply: Vec<u8>) -> Step {
    Step {
        code,
        params,
        write: None,
        reply,
    }
}
#[test]
fn malformed_filtered_handles_fall_back_to_standard_real_handles() {
    block_on(async {
        let mut s = Session::attached(
            Script::new(vec![
                get(FILTER_COUNT, vec![1, 0, 0, 0]),
                get(FILTER_HANDLES, vec![1, 0, 0]),
                operation(
                    fujimod_ptp::GET_OBJECT_HANDLES,
                    vec![u32::MAX, 0, 0],
                    vec![1, 0, 0, 0, 9, 0, 0, 16],
                ),
            ]),
            1,
        );
        assert_eq!(
            list_handles(&mut s, Profile::XApp, 10).await.unwrap(),
            vec![0x10000009]
        );
        s.into_inner().done();
    });
}
#[test]
fn filtered_fallback_never_bypasses_limits_or_filter_scope() {
    block_on(async {
        let mut s = Session::attached(Script::new(vec![get(FILTER_COUNT, vec![100, 0, 0, 0])]), 1);
        assert!(list_handles(&mut s, Profile::XApp, 10).await.is_err());
        s.into_inner().done();
        let mut s = Session::attached(
            Script::new(vec![
                set(0xd603, vec![1, 0]),
                get(FILTER_COUNT, vec![1, 0, 0, 0]),
                get(FILTER_HANDLES, vec![1]),
            ]),
            1,
        );
        let mut gallery = Gallery {
            profile: Profile::XApp,
            sd_card_slot: SdCardSlot::One,
            import: Some(import_metadata()),
            handles: vec![4],
        };
        assert!(
            apply_filter(
                &mut s,
                &mut gallery,
                Filter::StarRating,
                &fujimod_ptp::Value::U16(1),
                10
            )
            .await
            .is_err()
        );
        assert!(gallery.handles.is_empty());
        s.into_inner().done();
    });
}
#[test]
fn thumbnail_primes_the_exact_handle() {
    block_on(async {
        for (profile, code) in [
            (Profile::Legacy, fujimod_ptp::GET_THUMB),
            (Profile::XApp, GET_PREVIEW_THUMB),
        ] {
            let mut s = Session::attached(
                Script::new(vec![
                    operation(fujimod_ptp::GET_OBJECT_INFO, vec![9], info(3)),
                    operation(code, vec![9], vec![1, 2, 3]),
                ]),
                1,
            );
            assert_eq!(thumbnail(&mut s, profile, 9).await.unwrap(), vec![1, 2, 3]);
            s.into_inner().done();
        }
    });
}
fn selected_event(state: u32) -> Vec<u8> {
    let mut b = vec![1, 0];
    b.extend(0xdf00u16.to_le_bytes());
    b.extend(state.to_le_bytes());
    b
}
#[derive(Default)]
struct SelectedDisk {
    bytes: Vec<u8>,
    saved: Vec<fujimod_fuji_wireless::Photo>,
}
impl fujimod_fuji_wireless::import::Destination for SelectedDisk {
    fn saved(&self, _: &str, p: &fujimod_fuji_wireless::Photo) -> bool {
        self.saved.contains(p)
    }
    async fn resume(
        &mut self,
        _: &str,
        _: &fujimod_fuji_wireless::Photo,
    ) -> fujimod_fuji_wireless::Result<u32> {
        self.bytes.clear();
        Ok(0)
    }
    async fn write(&mut self, offset: u32, bytes: &[u8]) -> fujimod_fuji_wireless::Result<()> {
        assert_eq!(offset as usize, self.bytes.len());
        self.bytes.extend(bytes);
        Ok(())
    }
    async fn complete(
        &mut self,
        _: &str,
        p: &fujimod_fuji_wireless::Photo,
    ) -> fujimod_fuji_wireless::Result<()> {
        self.saved.push(p.clone());
        Ok(())
    }
}
fn limits() -> SelectedLimits {
    SelectedLimits {
        max_offers: 3,
        max_event_polls: 10,
        poll_interval: std::time::Duration::ZERO,
        max_object_bytes: 100,
    }
}
fn selected_transfer(size: u32, next: u32) -> Vec<Step> {
    vec![
        get(EVENTS, vec![0, 0]),
        set(0xd227, vec![1, 0]),
        operation(fujimod_ptp::GET_OBJECT_INFO, vec![1], info(size)),
        operation(
            fujimod_ptp::GET_PARTIAL_OBJECT,
            vec![1, 0, fujimod_fuji_wireless::PART],
            vec![7; size as usize],
        ),
        get(EVENTS, selected_event(next)),
        set(0xd227, vec![0, 0]),
    ]
}
#[test]
fn selected_queue_reuses_handle_one_and_keeps_end_events() {
    block_on(async {
        let mut steps = vec![
            get(EVENTS, selected_event(1)),
            set(CLIENT_STATE, vec![1, 0]),
        ];
        steps.extend(selected_transfer(3, 1));
        steps.extend(selected_transfer(4, 2));
        let mut s = Session::attached(Script::new(steps), 1);
        let mut disk = SelectedDisk::default();
        let result = receive_selected(&mut s, "camera", &mut disk, limits(), |_| true)
            .await
            .unwrap();
        assert_eq!((result.offers, result.saved, result.skipped), (2, 2, 0));
        assert_eq!(disk.saved.len(), 2);
        s.into_inner().done();
    });
}
#[test]
fn selected_duplicate_is_consumed_without_duplicate_write() {
    block_on(async {
        let mut steps = vec![
            get(EVENTS, selected_event(1)),
            set(CLIENT_STATE, vec![1, 0]),
        ];
        steps.extend(selected_transfer(3, 1));
        steps.extend(selected_transfer(3, 2));
        let mut s = Session::attached(Script::new(steps), 1);
        let mut disk = SelectedDisk::default();
        let result = receive_selected(&mut s, "camera", &mut disk, limits(), |_| true)
            .await
            .unwrap();
        assert_eq!((result.saved, result.skipped), (1, 1));
        assert_eq!(disk.saved.len(), 1);
        s.into_inner().done();
    });
}
#[test]
fn selected_cancel_and_oversize_restore_transfer_property() {
    block_on(async {
        for cancel in [false, true] {
            let mut steps = vec![
                get(EVENTS, selected_event(1)),
                set(CLIENT_STATE, vec![1, 0]),
                get(EVENTS, vec![0, 0]),
                set(0xd227, vec![1, 0]),
                operation(
                    fujimod_ptp::GET_OBJECT_INFO,
                    vec![1],
                    info(if cancel { 3 } else { 101 }),
                ),
                get(EVENTS, vec![0, 0]),
                set(0xd227, vec![0, 0]),
            ];
            let mut s = Session::attached(Script::new(std::mem::take(&mut steps)), 1);
            assert!(
                receive_selected(&mut s, "c", &mut SelectedDisk::default(), limits(), |p| p
                    .offers
                    == 0)
                .await
                .is_err()
            );
            s.into_inner().done();
        }
    });
}
#[test]
fn selected_offer_and_poll_budgets_are_enforced() {
    block_on(async {
        let mut steps = vec![
            get(EVENTS, selected_event(1)),
            set(CLIENT_STATE, vec![1, 0]),
        ];
        steps.extend(selected_transfer(3, 1));
        let mut s = Session::attached(Script::new(steps), 1);
        assert!(
            receive_selected(
                &mut s,
                "c",
                &mut SelectedDisk::default(),
                SelectedLimits {
                    max_offers: 1,
                    ..limits()
                },
                |_| true
            )
            .await
            .is_err()
        );
        s.into_inner().done();
        let mut s = Session::attached(Script::new(vec![get(EVENTS, vec![0, 0])]), 1);
        assert!(
            receive_selected(
                &mut s,
                "c",
                &mut SelectedDisk::default(),
                SelectedLimits {
                    max_event_polls: 1,
                    ..limits()
                },
                |_| true
            )
            .await
            .is_err()
        );
        s.into_inner().done();
    });
}

#[test]
fn selection_withdrawn_before_download_does_not_touch_handle_one() {
    block_on(async {
        let steps = vec![
            get(EVENTS, selected_event(1)),
            set(CLIENT_STATE, vec![1, 0]),
            get(EVENTS, selected_event(2)),
        ];
        let mut s = Session::attached(Script::new(steps), 1);
        let mut disk = SelectedDisk::default();
        let status = receive_selected(&mut s, "camera", &mut disk, limits(), |_| true)
            .await
            .unwrap();
        assert_eq!(status.offers, 0);
        assert!(disk.saved.is_empty());
        s.into_inner().done();
    });
}

fn import_metadata() -> ImportMetadata {
    let mut bytes = vec![
        2, 0, 0, 0, 20, 0, 0, 0, 3, 0xd6, 4, 0, 1, 0, 0, 0, 0, 1, 0, 0, 63, 0, 1, 0,
    ];
    let mut folder = vec![2, 0xd6, 0xff, 0xff, 1, 1, 0, 0, 1, 0, 0, 2, 2, 0];
    for name in ["100_TEST", "101_TEST"] {
        fujimod_ptp::write_string(&mut folder, name);
    }
    bytes.extend(((folder.len() + 4) as u32).to_le_bytes());
    bytes.extend(folder);
    ImportMetadata {
        require_filtered_handles: false,
        filter_properties: bytes,
        dates: vec![],
    }
}

#[test]
fn folder_enumeration_and_rating_range_are_checked_before_filter_writes() {
    use fujimod_ptp::Value;
    let metadata = import_metadata();
    let properties = metadata.descriptors().unwrap();
    assert!(properties[&0xd602].accepts(&Value::String("101_TEST".into())));
    assert!(!properties[&0xd602].accepts(&Value::String("102_TEST".into())));
    assert!(properties[&0xd603].accepts(&Value::U16(63)));
    for len in 0..metadata.filter_properties.len() {
        let mut cut = metadata.clone();
        cut.filter_properties.truncate(len);
        assert!(cut.descriptors().is_err(), "{len}");
    }
    let mut bad = metadata.clone();
    bad.filter_properties[4] = 3;
    assert!(bad.descriptors().is_err());
    bad = metadata.clone();
    bad.filter_properties[28] = 3;
    assert!(bad.descriptors().is_err());
    block_on(async {
        let mut s = Session::attached(Script::new(vec![]), 1);
        let mut gallery = Gallery {
            profile: Profile::XApp,
            sd_card_slot: SdCardSlot::One,
            handles: vec![5],
            import: Some(metadata),
        };
        for value in [Value::U32(1), Value::U16(64)] {
            assert!(
                apply_filter(&mut s, &mut gallery, Filter::StarRating, &value, 10)
                    .await
                    .is_err()
            );
            assert_eq!(gallery.handles, [5]);
        }
        s.into_inner().done();
    });
}

#[test]
fn originals_align_xapp_resume_and_short_answers_without_duplicate_writes() {
    use fujimod_fuji_wireless::{CORRECT_FILE_SIZE, PART, Photo, Result, import::Destination};
    struct Disk {
        bytes: Vec<u8>,
        writes: Vec<(u32, usize)>,
        complete: bool,
    }
    impl Destination for Disk {
        fn saved(&self, _: &str, _: &Photo) -> bool {
            false
        }
        async fn resume(&mut self, _: &str, _: &Photo) -> Result<u32> {
            Ok(self.bytes.len() as u32)
        }
        async fn write(&mut self, offset: u32, data: &[u8]) -> Result<()> {
            assert_eq!(offset as usize, self.bytes.len());
            self.writes.push((offset, data.len()));
            self.bytes.extend_from_slice(data);
            Ok(())
        }
        async fn complete(&mut self, _: &str, _: &Photo) -> Result<()> {
            self.complete = true;
            Ok(())
        }
    }
    block_on(async {
        let original: Vec<u8> = (0..1200).map(|n| (n % 251) as u8).collect();
        for profile in [Profile::XApp, Profile::Legacy, Profile::LegacyRemote] {
            let mut steps = if profile == Profile::XApp {
                vec![set(COMPRESS_SMALL, vec![2, 0])]
            } else {
                vec![get(EVENTS, vec![0, 0])]
            };
            steps.extend([
                set(CORRECT_FILE_SIZE, vec![1, 0]),
                operation(fujimod_ptp::GET_OBJECT_INFO, vec![9], info(1200)),
            ]);
            let first = if profile == Profile::XApp { 512 } else { 513 };
            let second = if profile == Profile::XApp { 512 } else { 777 };
            steps.extend([
                operation(
                    fujimod_ptp::GET_PARTIAL_OBJECT,
                    vec![9, first, PART],
                    original[first as usize..777].to_vec(),
                ),
                operation(
                    fujimod_ptp::GET_PARTIAL_OBJECT,
                    vec![9, second, PART],
                    original[second as usize..].to_vec(),
                ),
            ]);
            steps.push(if profile == Profile::XApp {
                set(COMPRESS_SMALL, vec![2, 0])
            } else {
                get(EVENTS, vec![0, 0])
            });
            steps.push(set(CORRECT_FILE_SIZE, vec![0, 0]));
            let mut s = Session::attached(Script::new(steps), 1);
            let mut disk = Disk {
                bytes: original[..513].to_vec(),
                writes: vec![],
                complete: false,
            };
            let progress = download_original(&mut s, profile, 9, "camera", &mut disk, |_| true)
                .await
                .unwrap();
            assert_eq!(disk.bytes, original);
            assert_eq!(disk.writes, [(513, 264), (777, 423)]);
            assert!(disk.complete);
            assert_eq!((progress.saved, progress.bytes), (1, 1200));
            s.into_inner().done();
        }
    });
}

#[test]
fn xapp_aligned_original_refuses_overlap_only_empty_and_oversized_answers() {
    use fujimod_fuji_wireless::{CORRECT_FILE_SIZE, PART, Photo, Result, import::Destination};
    struct Disk;
    impl Destination for Disk {
        fn saved(&self, _: &str, _: &Photo) -> bool {
            false
        }
        async fn resume(&mut self, _: &str, _: &Photo) -> Result<u32> {
            Ok(777)
        }
        async fn write(&mut self, _: u32, _: &[u8]) -> Result<()> {
            panic!("invalid response must not write")
        }
        async fn complete(&mut self, _: &str, _: &Photo) -> Result<()> {
            panic!("incomplete original must not publish")
        }
    }
    block_on(async {
        for length in [0, 264, 265, 689] {
            let mut s = Session::attached(
                Script::new(vec![
                    set(COMPRESS_SMALL, vec![2, 0]),
                    set(CORRECT_FILE_SIZE, vec![1, 0]),
                    operation(fujimod_ptp::GET_OBJECT_INFO, vec![9], info(1200)),
                    operation(
                        fujimod_ptp::GET_PARTIAL_OBJECT,
                        vec![9, 512, PART],
                        vec![1; length],
                    ),
                    set(COMPRESS_SMALL, vec![2, 0]),
                    set(CORRECT_FILE_SIZE, vec![0, 0]),
                ]),
                1,
            );
            assert!(
                download_original(&mut s, Profile::XApp, 9, "camera", &mut Disk, |_| true)
                    .await
                    .is_err()
            );
            s.into_inner().done();
        }
    });
}

#[test]
fn xapp_indicators_use_only_one_event_response() {
    assert_eq!(XAppBattery::from_events(&[(0xdf00, 1)]), None);
    for (raw, expected) in (6..=11).zip([0.1, 0.2, 0.4, 0.6, 0.8, 1.0]) {
        let sample = XAppBattery::from_events(&[(0xd242, 42), (0x5001, 1), (0xd242, raw)]).unwrap();
        assert_eq!(sample.fraction(), Some(expected));
        assert_eq!(sample.level, Some(1));
    }
    for raw in 1..=3 {
        let sample = XAppBattery::from_events(&[(0xd242, 0), (0x5001, raw)]).unwrap();
        assert_eq!(sample.fraction(), Some(f64::from(raw) / 3.0));
    }
    let unknown = XAppBattery::from_events(&[(0xd242, 12), (0x5001, 4)]).unwrap();
    assert_eq!(unknown.multi, Some(12));
    assert_eq!(unknown.fraction(), None);
}

#[test]
fn explicit_battery_refresh_is_xapp_only_and_does_not_drain_events() {
    block_on(async {
        let mut gallery = Gallery {
            profile: Profile::LegacyRemote,
            sd_card_slot: SdCardSlot::Single,
            handles: vec![],
            import: None,
        };
        let mut s = Session::attached(
            Script::new(vec![
                get(0xd242, vec![10, 0]),
                get(0x5001, vec![2]),
                get(0xd242, vec![0, 0]),
                get(0x5001, vec![3, 0]),
                get(0xd242, vec![8]),
            ]),
            1,
        );
        assert!(gallery.xapp_battery(&mut s).await.is_err());
        gallery.profile = Profile::XApp;
        let sample = gallery.xapp_battery(&mut s).await.unwrap();
        assert_eq!(sample.fraction(), Some(0.8));
        assert_eq!(sample.level, Some(2));
        assert_eq!(
            gallery.xapp_battery(&mut s).await.unwrap().fraction(),
            Some(1.0)
        );
        assert!(gallery.xapp_battery(&mut s).await.is_err());
        s.into_inner().done();
    });
}
