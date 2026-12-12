use fujimod_fuji_wireless::{
    Photo,
    import::Destination,
    storage::{Disk, Tagging},
};
use fujimod_photo_metadata::{
    CaptureTime, GeotagOptions, Location, SkipReason, Track, TrackPoint, read,
};
use futures_lite::future::block_on;
use std::{
    fs,
    sync::{Arc, Mutex},
};

const JPEG: &[u8] = b"\xff\xd8\xff\xd9";
fn track() -> Track {
    Track::new(
        [0, 10]
            .into_iter()
            .map(|second| TrackPoint {
                unix_seconds: second,
                nanosecond: 0,
                location: Location {
                    latitude: 10.0 + second as f64,
                    longitude: 30.0,
                    altitude_meters: None,
                },
            })
            .collect(),
    )
    .unwrap()
}
async fn save(disk: &mut Disk<'_>, name: &str, date: &str, bytes: &[u8]) -> Vec<u8> {
    let photo = Photo {
        filename: name.into(),
        capture_date: date.into(),
        size: bytes.len() as u32,
    };
    assert_eq!(disk.resume("camera", &photo).await.unwrap(), 0);
    disk.write(0, bytes).await.unwrap();
    disk.complete("camera", &photo).await.unwrap();
    let publication = disk.lookup("camera", &photo).unwrap().unwrap();
    // Receipt identity remains the original camera object, even after rewriting.
    assert_eq!(publication.photo, photo);
    assert!(disk.saved("camera", &photo));
    fs::read(publication.path).unwrap()
}
fn latitude(bytes: &[u8]) -> f64 {
    read(bytes).unwrap().location().unwrap().unwrap().latitude
}
// Minimal little-endian EXIF with DateTimeOriginal and OffsetTimeOriginal.
fn dated_jpeg() -> Vec<u8> {
    let mut tiff = b"II\x2a\0\x08\0\0\0".to_vec();
    tiff.extend_from_slice(&1u16.to_le_bytes());
    tiff.extend_from_slice(&0x8769u16.to_le_bytes());
    tiff.extend_from_slice(&4u16.to_le_bytes());
    tiff.extend_from_slice(&1u32.to_le_bytes());
    tiff.extend_from_slice(&26u32.to_le_bytes());
    tiff.extend_from_slice(&0u32.to_le_bytes());
    tiff.extend_from_slice(&2u16.to_le_bytes());
    for (tag, count, offset) in [(0x9003u16, 20u32, 56u32), (0x9011, 7, 76)] {
        tiff.extend_from_slice(&tag.to_le_bytes());
        tiff.extend_from_slice(&2u16.to_le_bytes());
        tiff.extend_from_slice(&count.to_le_bytes());
        tiff.extend_from_slice(&offset.to_le_bytes());
    }
    tiff.extend_from_slice(&0u32.to_le_bytes());
    tiff.extend_from_slice(b"1970:01:01 01:00:00\0+01:00\0");
    let mut jpeg = vec![0xff, 0xd8, 0xff, 0xe1];
    jpeg.extend_from_slice(&((tiff.len() + 8) as u16).to_be_bytes());
    jpeg.extend_from_slice(b"Exif\0\0");
    jpeg.extend(tiff);
    jpeg.extend_from_slice(&[0xff, 0xd9]);
    jpeg
}

#[test]
fn fallback_is_opt_in_and_each_original_keeps_its_own_date() {
    block_on(async {
        for enabled in [false, true] {
            let root = tempfile::tempdir().unwrap();
            let mut disk = Disk::open(root.path()).unwrap().with_geotagging(
                track(),
                GeotagOptions::default(),
                1024,
            );
            if enabled {
                disk = disk.with_camera_date_fallback();
            }
            for (name, date, expected) in [
                ("a.jpg", "19700101T000000Z", 10.0),
                ("b.jpg", "19700101T000010Z", 20.0),
            ] {
                let bytes = save(&mut disk, name, date, JPEG).await;
                if enabled {
                    assert_eq!(latitude(&bytes), expected);
                } else {
                    assert_eq!(bytes, JPEG);
                }
            }
            // Both rewritten originals remain staged unchanged, not substituted by tagged output.
            let originals: Vec<_> = fs::read_dir(root.path().join(".fujimod-import"))
                .unwrap()
                .map(|entry| entry.unwrap().path())
                .filter(|path| path.extension().is_some_and(|ext| ext == "part"))
                .collect();
            if enabled {
                assert_eq!(originals.len(), 2);
                for path in originals {
                    assert_eq!(fs::read(path).unwrap(), JPEG);
                }
            }
        }
    });
}

#[test]
fn malformed_unmatched_and_unzoned_dates_do_not_tag() {
    block_on(async {
        let root = tempfile::tempdir().unwrap();
        let events = Arc::new(Mutex::new(Vec::new()));
        let collected = events.clone();
        let mut disk = Disk::open(root.path())
            .unwrap()
            .with_geotagging(track(), GeotagOptions::default(), 1024)
            .with_camera_date_fallback()
            .on_published(move |_, status| collected.lock().unwrap().push(status.clone()));
        for (name, date) in [
            ("bad.jpg", "19700230T000000Z"),
            ("wrong.jpg", "20260101T000000Z"),
            ("local.jpg", "19700101T000000"),
        ] {
            assert_eq!(save(&mut disk, name, date, JPEG).await, JPEG);
        }
        assert_eq!(
            *events.lock().unwrap(),
            vec![
                Tagging::Skipped(SkipReason::MissingCaptureTime),
                Tagging::Skipped(SkipReason::NoTrackMatch),
                Tagging::Skipped(SkipReason::MissingUtcOffset)
            ]
        );
    });
}

#[test]
fn exif_zone_wins_over_ptp_but_explicit_capture_time_wins_over_both() {
    block_on(async {
        let original = dated_jpeg();
        let before = read(&original).unwrap();
        for explicit in [false, true] {
            let root = tempfile::tempdir().unwrap();
            let options = GeotagOptions {
                capture_time: explicit.then(|| {
                    CaptureTime::parse("1970:01:01 00:00:10", Some("+00:00"), None).unwrap()
                }),
                ..Default::default()
            };
            let mut disk = Disk::open(root.path())
                .unwrap()
                .with_geotagging(track(), options, 1024)
                .with_camera_date_fallback();
            for (name, date) in [
                ("first.jpg", "19700101T000010Z"),
                ("second.jpg", "20260101T120000Z"),
            ] {
                let output = save(&mut disk, name, date, &original).await;
                assert_eq!(latitude(&output), if explicit { 20.0 } else { 10.0 });
                let after = read(&output).unwrap();
                assert_eq!(after.exif.get(&0x9003), before.exif.get(&0x9003));
                assert_eq!(after.exif.get(&0x9011), before.exif.get(&0x9011));
                assert_eq!(
                    after.capture_time().unwrap(),
                    before.capture_time().unwrap()
                );
            }
        }
    });
}

#[test]
fn caller_offset_resolves_a_camera_date_without_zone() {
    block_on(async {
        let root = tempfile::tempdir().unwrap();
        let options = GeotagOptions {
            fallback_utc_offset_seconds: Some(3600),
            ..Default::default()
        };
        let mut disk = Disk::open(root.path())
            .unwrap()
            .with_geotagging(track(), options, 1024)
            .with_camera_date_fallback();
        let output = save(&mut disk, "local.jpg", "19700101T010010", JPEG).await;
        assert_eq!(latitude(&output), 20.0);
    });
}
