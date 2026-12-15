use super::*;
use fujimod_fuji_wireless::{CORRECT_FILE_SIZE, Error, PART, Photo, Result, import::Destination};
use std::time::Duration;
fn bounds() -> BatchLimits {
    BatchLimits {
        max_items: 3,
        max_object_bytes: 100,
        max_total_bytes: 200,
        item_timeout: Duration::from_secs(1),
        cleanup_timeout: Duration::from_secs(1),
    }
}
fn gallery() -> Gallery {
    Gallery {
        profile: Profile::XApp,
        sd_card_slot: SdCardSlot::Single,
        handles: vec![10, 20],
        import: None,
    }
}
fn original(handle: u32, size: u32) -> Vec<u8> {
    let mut bytes = info(size);
    bytes.truncate(52);
    fujimod_ptp::write_string(&mut bytes, &format!("DSCF{handle:04}.JPG"));
    bytes.extend([0; 3]);
    bytes
}
fn item(handle: u32, size: u32) -> BatchItem {
    BatchItem {
        handle,
        expected: fujimod_ptp::ObjectInfo::parse(&original(handle, size)).unwrap(),
    }
}
fn prepare(handle: u32, size: u32) -> Vec<Step> {
    vec![
        get(EVENTS, vec![0, 0]),
        set(COMPRESS_SMALL, vec![2, 0]),
        set(CORRECT_FILE_SIZE, vec![1, 0]),
        operation(
            fujimod_ptp::GET_OBJECT_INFO,
            vec![handle],
            original(handle, size),
        ),
    ]
}
fn cleanup() -> Vec<Step> {
    vec![
        set(COMPRESS_SMALL, vec![2, 0]),
        set(CORRECT_FILE_SIZE, vec![0, 0]),
    ]
}
#[test]
fn batch_downloads_then_rechecks_and_skips_receipt() {
    block_on(async {
        let mut steps = prepare(10, 3);
        steps.push(operation(
            fujimod_ptp::GET_PARTIAL_OBJECT,
            vec![10, 0, PART],
            vec![1, 2, 3],
        ));
        steps.extend(cleanup());
        // Recheck the second original before consulting its existing receipt.
        let mut second = prepare(20, 3);
        second[0] = get(EVENTS, selected_event(20));
        steps.extend(second);
        steps.extend(cleanup());
        let mut s = Session::attached(Script::new(steps), 1);
        let mut disk = SelectedDisk::default();
        let selection = [item(10, 3), item(20, 3)];
        disk.saved.push(Photo::from(&selection[1].expected));
        let progress = download_batch(
            &mut s,
            BatchSelection {
                gallery: &gallery(),
                items: &selection,
                camera: "camera",
            },
            &mut disk,
            bounds(),
            |_| true,
        )
        .await
        .unwrap();
        assert_eq!(
            (
                progress.completed,
                progress.saved,
                progress.skipped,
                progress.bytes
            ),
            (2, 1, 1, 6)
        );
        s.into_inner().done();
    });
}
#[test]
fn invalid_selection_and_state_never_download() {
    block_on(async {
        let mut ambiguous = item(10, 3);
        ambiguous.handle = 20;
        let mut unnamed = item(10, 3);
        unnamed.expected.filename.clear();
        let mut folder = item(10, 3);
        folder.expected.format = 0x3001;
        for items in [
            vec![item(10, 3), ambiguous],
            vec![unnamed],
            vec![folder],
            vec![item(10, 3), item(10, 3)],
            vec![item(30, 3)],
            vec![item(10, 101)],
            vec![item(10, 0)],
        ] {
            let mut s = Session::attached(Script::new(vec![]), 1);
            assert!(
                download_batch(
                    &mut s,
                    BatchSelection {
                        gallery: &gallery(),
                        items: &items,
                        camera: "camera"
                    },
                    &mut SelectedDisk::default(),
                    bounds(),
                    |_| true
                )
                .await
                .is_err()
            );
            s.into_inner().done();
        }
        for state in [0, 1, 3, 8, 11, 21] {
            let mut s = Session::attached(Script::new(vec![get(EVENTS, selected_event(state))]), 1);
            assert!(
                download_batch(
                    &mut s,
                    BatchSelection {
                        gallery: &gallery(),
                        items: &[item(10, 3)],
                        camera: "camera"
                    },
                    &mut SelectedDisk::default(),
                    bounds(),
                    |_| true
                )
                .await
                .is_err()
            );
            s.into_inner().done();
        }
    });
}
#[test]
fn changed_identity_cleans_up_before_receipt_lookup() {
    block_on(async {
        let mut steps = prepare(10, 4);
        steps.extend(cleanup());
        let mut s = Session::attached(Script::new(steps), 1);
        assert!(
            download_batch(
                &mut s,
                BatchSelection {
                    gallery: &gallery(),
                    items: &[item(10, 3)],
                    camera: "camera"
                },
                &mut SelectedDisk::default(),
                bounds(),
                |_| true
            )
            .await
            .is_err()
        );
        s.into_inner().done();
    });
}
#[derive(Default)]
struct Interrupted {
    bytes: Vec<u8>,
    complete: bool,
}
impl Destination for Interrupted {
    fn saved(&self, _: &str, _: &Photo) -> bool {
        self.complete
    }
    async fn resume(&mut self, _: &str, _: &Photo) -> Result<u32> {
        Ok(self.bytes.len() as u32)
    }
    async fn write(&mut self, offset: u32, bytes: &[u8]) -> Result<()> {
        assert_eq!(offset as usize, self.bytes.len());
        self.bytes.extend(bytes);
        Ok(())
    }
    async fn complete(&mut self, _: &str, _: &Photo) -> Result<()> {
        self.complete = true;
        Ok(())
    }
}
#[test]
fn canceled_partial_resumes_after_fresh_identity_check() {
    block_on(async {
        let mut steps = prepare(10, 5);
        steps.push(operation(
            fujimod_ptp::GET_PARTIAL_OBJECT,
            vec![10, 0, PART],
            vec![1, 2, 3],
        ));
        steps.extend(cleanup());
        let mut s = Session::attached(Script::new(steps), 1);
        let mut disk = Interrupted::default();
        assert!(matches!(
            download_batch(
                &mut s,
                BatchSelection {
                    gallery: &gallery(),
                    items: &[item(10, 5)],
                    camera: "camera"
                },
                &mut disk,
                bounds(),
                |p| p.current.bytes < 3
            )
            .await,
            Err(Error::Canceled)
        ));
        assert_eq!(disk.bytes, [1, 2, 3]);
        assert!(!disk.complete);
        s.into_inner().done();
        let mut steps = prepare(10, 5);
        // XApp rounds the verified three-byte prefix down to 512-byte alignment.
        steps.push(operation(
            fujimod_ptp::GET_PARTIAL_OBJECT,
            vec![10, 0, PART],
            vec![1, 2, 3, 4, 5],
        ));
        steps.extend(cleanup());
        let mut s = Session::attached(Script::new(steps), 1);
        let p = download_batch(
            &mut s,
            BatchSelection {
                gallery: &gallery(),
                items: &[item(10, 5)],
                camera: "camera",
            },
            &mut disk,
            bounds(),
            |_| true,
        )
        .await
        .unwrap();
        assert_eq!(p.saved, 1);
        assert_eq!(disk.bytes, [1, 2, 3, 4, 5]);
        assert!(disk.complete);
        s.into_inner().done();
    });
}

struct Stalled;
impl Destination for Stalled {
    fn saved(&self, _: &str, _: &Photo) -> bool {
        false
    }
    async fn resume(&mut self, _: &str, _: &Photo) -> Result<u32> {
        futures_lite::future::pending().await
    }
    async fn write(&mut self, _: u32, _: &[u8]) -> Result<()> {
        panic!("not reached")
    }
    async fn complete(&mut self, _: &str, _: &Photo) -> Result<()> {
        panic!("not reached")
    }
}
#[test]
fn item_timeout_runs_independently_bounded_cleanup() {
    block_on(async {
        let mut steps = prepare(10, 3);
        steps.extend(cleanup());
        let mut s = Session::attached(Script::new(steps), 1);
        let limits = BatchLimits {
            item_timeout: Duration::from_millis(10),
            ..bounds()
        };
        assert!(matches!(
            download_batch(
                &mut s,
                BatchSelection {
                    gallery: &gallery(),
                    items: &[item(10, 3)],
                    camera: "camera"
                },
                &mut Stalled,
                limits,
                |_| true
            )
            .await,
            Err(Error::Timeout(_))
        ));
        s.into_inner().done();
    });
}
#[test]
fn aggregate_limit_and_initial_cancel_do_no_io() {
    block_on(async {
        let mut s = Session::attached(Script::new(vec![]), 1);
        assert!(
            download_batch(
                &mut s,
                BatchSelection {
                    gallery: &gallery(),
                    items: &[item(10, 3), item(20, 4)],
                    camera: "camera"
                },
                &mut SelectedDisk::default(),
                BatchLimits {
                    max_total_bytes: 6,
                    ..bounds()
                },
                |_| true
            )
            .await
            .is_err()
        );
        assert!(matches!(
            download_batch(
                &mut s,
                BatchSelection {
                    gallery: &gallery(),
                    items: &[item(10, 3)],
                    camera: "camera"
                },
                &mut SelectedDisk::default(),
                bounds(),
                |_| false
            )
            .await,
            Err(Error::Canceled)
        ));
        s.into_inner().done();
    });
}
