use super::*;
use fujimod_fuji_wireless::{CORRECT_FILE_SIZE, Error, gallery::resized_batch::*};
use std::time::Duration;
fn original(size: u32) -> Vec<u8> {
    let mut data = info(size);
    data.truncate(52);
    fujimod_ptp::write_string(&mut data, "DSCF0001.JPG");
    data.extend([0; 3]);
    data
}
fn check(size: u32) -> Vec<Step> {
    vec![
        set(COMPRESS_SMALL, vec![2, 0]),
        set(CORRECT_FILE_SIZE, vec![1, 0]),
        operation(fujimod_ptp::GET_OBJECT_INFO, vec![9], original(size)),
        set(COMPRESS_SMALL, vec![2, 0]),
        set(CORRECT_FILE_SIZE, vec![0, 0]),
    ]
}
fn limits() -> ResizedBatchLimits {
    ResizedBatchLimits {
        max_items: 2,
        max_total_bytes: 200,
        item_timeout: Duration::from_secs(1),
        cleanup_timeout: Duration::from_secs(1),
        output: ResizedOptions {
            rate: 1,
            max_bytes: 100,
            part_bytes: 100,
        },
    }
}
#[test]
fn durable_resized_batch_rechecks_original_and_skips_separate_receipt() {
    block_on(async {
        let root = tempfile::tempdir().unwrap();
        let mut disk = ResizedDisk::new(root.path()).unwrap();
        let gallery = Gallery {
            profile: Profile::XApp,
            sd_card_slot: SdCardSlot::Single,
            handles: vec![9],
            import: None,
        };
        let items = [BatchItem {
            handle: 9,
            expected: fujimod_ptp::ObjectInfo::parse(&original(1000)).unwrap(),
        }];
        let mut steps = vec![get(EVENTS, vec![0, 0])];
        steps.extend(check(1000));
        steps.extend([
            set(0xd22e, vec![1, 0]),
            set(COMPRESS_SMALL, vec![1, 0]),
            set(CORRECT_FILE_SIZE, vec![1, 0]),
            operation(fujimod_ptp::GET_OBJECT_INFO, vec![9], original(777)),
            operation(fujimod_ptp::GET_PARTIAL_OBJECT, vec![9, 0, 100], jpeg()),
            set(COMPRESS_SMALL, vec![2, 0]),
            set(CORRECT_FILE_SIZE, vec![0, 0]),
        ]);
        steps.extend(check(1000));
        let mut s = Session::attached(Script::new(steps), 1);
        let result = download_resized_batch(
            &mut s,
            BatchSelection {
                gallery: &gallery,
                items: &items,
                camera: "camera",
            },
            &mut disk,
            limits(),
            |_| true,
        )
        .await
        .unwrap();
        assert_eq!(result.bytes, jpeg().len() as u64);
        s.into_inner().done();
        let mut steps = vec![get(EVENTS, vec![0, 0])];
        steps.extend(check(1000));
        let mut s = Session::attached(Script::new(steps), 1);
        let result = download_resized_batch(
            &mut s,
            BatchSelection {
                gallery: &gallery,
                items: &items,
                camera: "camera",
            },
            &mut disk,
            limits(),
            |_| true,
        )
        .await
        .unwrap();
        assert_eq!(result.skipped, 1);
        s.into_inner().done();
        let mut steps = vec![get(EVENTS, vec![0, 0])];
        steps.extend(check(1001));
        let mut s = Session::attached(Script::new(steps), 1);
        assert!(
            download_resized_batch(
                &mut s,
                BatchSelection {
                    gallery: &gallery,
                    items: &items,
                    camera: "camera"
                },
                &mut disk,
                limits(),
                |_| true
            )
            .await
            .is_err()
        );
        s.into_inner().done();
    });
}
#[test]
fn disk_rate_identity_drop_conflict_and_recovery() {
    let root = tempfile::tempdir().unwrap();
    let mut disk = ResizedDisk::new(root.path()).unwrap();
    let info = fujimod_ptp::ObjectInfo::parse(&original(1000)).unwrap();
    let id = ResizedIdentity::new("camera", &info, 1);
    let mut sink = disk.open(&id).unwrap();
    sink.write(b"abcd").unwrap();
    drop(sink);
    assert_eq!(disk.saved(&id).unwrap(), None);
    // Recover an identical orphan output without overwriting it.
    std::fs::write(disk.output_path(&id).unwrap(), b"abcd").unwrap();
    let mut sink = disk.open(&id).unwrap();
    sink.write(b"abcd").unwrap();
    sink.finish(4).unwrap();
    assert_eq!(disk.saved(&id).unwrap(), Some(4));
    let other = ResizedIdentity::new("camera", &info, 0);
    assert_eq!(disk.saved(&other).unwrap(), None);
    std::fs::write(disk.output_path(&other).unwrap(), b"xxxx").unwrap();
    let mut sink = disk.open(&other).unwrap();
    sink.write(b"abcd").unwrap();
    assert!(matches!(sink.finish(4), Err(Error::Destination(_))));
    assert_eq!(
        std::fs::read(disk.output_path(&other).unwrap()).unwrap(),
        b"xxxx"
    );
}
