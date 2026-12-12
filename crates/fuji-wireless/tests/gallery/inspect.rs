use super::*;
use fujimod_fuji_wireless::{CORRECT_FILE_SIZE, PART, Photo};
use fujimod_photo_metadata::CaptureTime;
use fujimod_ptp::{GET_OBJECT_INFO, GET_PARTIAL_OBJECT, write_string};

fn dated_jpeg() -> Vec<u8> {
    // IFD0 points to an Exif IFD at byte 26. DateTimeOriginal follows at 44.
    let mut tiff = b"II*\0\x08\0\0\0".to_vec();
    for (tag, kind, count, value) in [(0x8769u16, 4u16, 1u32, 26u32), (0x9003, 2, 20, 44)] {
        tiff.extend(1u16.to_le_bytes());
        tiff.extend(tag.to_le_bytes());
        tiff.extend(kind.to_le_bytes());
        tiff.extend(count.to_le_bytes());
        tiff.extend(value.to_le_bytes());
        tiff.extend([0; 4]);
    }
    tiff.extend(b"2025:02:03 04:05:06\0");
    let mut jpeg = vec![0xff, 0xd8, 0xff, 0xe1];
    jpeg.extend((tiff.len() as u16 + 8).to_be_bytes());
    jpeg.extend(b"Exif\0\0");
    jpeg.extend(tiff);
    jpeg.extend([0xff, 0xd9]);
    jpeg
}
fn transfer(name: &str, size: u32, reads: Vec<Step>) -> Vec<Step> {
    let mut object = info(size);
    object.truncate(52);
    write_string(&mut object, name);
    write_string(&mut object, "2");
    object.extend([0, 0]);
    let mut steps = vec![
        set(COMPRESS_SMALL, vec![2, 0]),
        set(CORRECT_FILE_SIZE, vec![1, 0]),
        operation(GET_OBJECT_INFO, vec![17], object),
    ];
    steps.extend(reads);
    steps.extend([
        set(COMPRESS_SMALL, vec![2, 0]),
        set(CORRECT_FILE_SIZE, vec![0, 0]),
    ]);
    steps
}
fn partial(offset: u32, length: u32, data: Vec<u8>) -> Step {
    operation(GET_PARTIAL_OBJECT, vec![17, offset, length], data)
}
#[test]
fn date_probe_and_download_keep_original_identity_and_reject_reused_handles() {
    block_on(async {
        let jpeg = dated_jpeg();
        let size = jpeg.len() as u32;
        let mut steps = transfer("A.JPG", size, vec![partial(0, size, jpeg.clone())]);
        steps.extend(transfer("B.JPG", size, vec![]));
        steps.extend(transfer(
            "A.JPG",
            size,
            vec![partial(0, PART, jpeg.clone())],
        ));
        let mut s = Session::attached(Script::new(steps), 1);
        let item = inspect_original(&mut s, Profile::XApp, 17).await.unwrap();
        assert_eq!(item.handle(), 17);
        assert_eq!(
            item.capture_time,
            Ok(Some(
                CaptureTime::parse("2025:02:03 04:05:06", None, None).unwrap()
            ))
        );
        let mut disk = SelectedDisk::default();
        assert!(
            item.download(&mut s, "camera", &mut disk, |_| true)
                .await
                .is_err()
        );
        assert!(disk.saved.is_empty());
        item.download(&mut s, "camera", &mut disk, |_| true)
            .await
            .unwrap();
        assert_eq!(disk.bytes, jpeg);
        assert_eq!(disk.saved, [Photo::from(item.info())]);
        assert_eq!(disk.saved[0].capture_date, "2");
        s.into_inner().done();
    });
}
#[test]
fn raf_limits_preview_reads_and_rejects_invalid_pointers_before_io() {
    block_on(async {
        let mut header = vec![0; 92];
        header[..16].copy_from_slice(b"FUJIFILMCCD-RAW ");
        header[84..88].copy_from_slice(&4096u32.to_be_bytes());
        header[88..92].copy_from_slice(&100_000u32.to_be_bytes());
        let mut steps = transfer(
            "A.raf",
            10_000_000,
            vec![
                partial(0, 92, header.clone()),
                partial(4096, 65536, dated_jpeg()),
            ],
        );
        steps.extend(transfer("B.RAF", 1024, vec![partial(0, 92, header)]));
        steps.extend(transfer("C.MOV", 700_000, vec![]));
        steps.extend(transfer(
            "D.JPG",
            700_000,
            vec![partial(0, 65536, vec![0xff, 0xd8])],
        ));
        let mut s = Session::attached(Script::new(steps), 1);
        let raf = inspect_original(&mut s, Profile::XApp, 17).await.unwrap();
        assert!(raf.capture_time.unwrap().is_some());
        for name in ["B.RAF", "C.MOV", "D.JPG"] {
            let item = inspect_original(&mut s, Profile::XApp, 17).await.unwrap();
            assert_eq!(item.info().filename, name);
            assert!(item.capture_time.is_err());
        }
        s.into_inner().done();
    })
}
