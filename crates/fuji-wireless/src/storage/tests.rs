use super::*;
mod recovery {
    use super::*;
    fn photo(name: &str, size: u32) -> Photo {
        Photo {
            filename: name.into(),
            capture_date: "20260101T000000".into(),
            size,
        }
    }
    #[test]
    fn interrupted_resume_checks_prefix_and_preserves_receipt_identity() {
        futures_lite::future::block_on(async {
            let dir = tempfile::tempdir().unwrap();
            let p = photo("../../DCIM\\evil.jpg", 6);
            let mut disk = Disk::new(dir.path().into(), None, GeotagOptions::default()).unwrap();
            assert_eq!(disk.resume("camera-a", &p).await.unwrap(), 0);
            disk.write(0, b"abc").await.unwrap();
            drop(disk);
            let mut disk = Disk::new(dir.path().into(), None, GeotagOptions::default()).unwrap();
            assert_eq!(disk.resume("camera-a", &p).await.unwrap(), 3);
            disk.write(3, b"def").await.unwrap();
            disk.complete("camera-a", &p).await.unwrap();
            assert!(disk.saved("camera-a", &p));
            assert!(!disk.saved("camera-b", &p));
            let receipt = disk
                .find(&Identity {
                    camera: "camera-a".into(),
                    photo: p.clone(),
                })
                .unwrap()
                .unwrap();
            assert!(!receipt.output.contains('/') && !receipt.output.contains('\\'));
            assert_eq!(
                fs::read(dir.path().join(receipt.output)).unwrap(),
                b"abcdef"
            );
        });
    }
    #[test]
    fn corruption_and_collisions_fail_without_overwriting() {
        futures_lite::future::block_on(async {
            let dir = tempfile::tempdir().unwrap();
            let p = photo("same.jpg", 3);
            let identity = Identity {
                camera: "c".into(),
                photo: p.clone(),
            };
            let k = key(&identity).unwrap();
            let mut disk = Disk::new(dir.path().into(), None, GeotagOptions::default()).unwrap();
            disk.resume("c", &p).await.unwrap();
            disk.write(0, b"abc").await.unwrap();
            drop(disk);
            fs::write(
                dir.path().join(".fujimod-import").join(format!("{k}.part")),
                b"bad",
            )
            .unwrap();
            let mut disk = Disk::new(dir.path().into(), None, GeotagOptions::default()).unwrap();
            assert!(disk.resume("c", &p).await.is_err());
            fs::write(
                dir.path().join(".fujimod-import").join(format!("{k}.part")),
                b"abc",
            )
            .unwrap();
            assert_eq!(disk.resume("c", &p).await.unwrap(), 3);
            let target = dir.path().join(format!("{k}-same.jpg"));
            fs::write(&target, b"existing").unwrap();
            assert!(disk.complete("c", &p).await.is_err());
            assert_eq!(fs::read(target).unwrap(), b"existing");
            assert!(!disk.saved("c", &p));
        });
    }
    #[test]
    fn uncommitted_tail_is_discarded_and_published_output_recovers() {
        futures_lite::future::block_on(async {
            let dir = tempfile::tempdir().unwrap();
            let p = photo("image.jpg", 3);
            let identity = Identity {
                camera: "c".into(),
                photo: p.clone(),
            };
            let k = key(&identity).unwrap();
            let mut disk = Disk::new(dir.path().into(), None, GeotagOptions::default()).unwrap();
            disk.resume("c", &p).await.unwrap();
            disk.write(0, b"abc").await.unwrap();
            drop(disk);
            let part = dir.path().join(".fujimod-import").join(format!("{k}.part"));
            OpenOptions::new()
                .append(true)
                .open(&part)
                .unwrap()
                .write_all(b"uncommitted")
                .unwrap();
            let mut disk = Disk::new(dir.path().into(), None, GeotagOptions::default()).unwrap();
            assert_eq!(disk.resume("c", &p).await.unwrap(), 3);
            assert_eq!(fs::metadata(part).unwrap().len(), 3);
            fs::write(dir.path().join(format!("{k}-image.jpg")), b"abc").unwrap();
            disk.complete("c", &p).await.unwrap();
            assert!(disk.saved("c", &p));
        });
    }
    #[test]
    fn geotag_skip_keeps_original_and_original_size_receipt() {
        futures_lite::future::block_on(async {
            let dir = tempfile::tempdir().unwrap();
            let bytes = b"\xff\xd8\xff\xd9";
            let p = photo("image.jpg", bytes.len() as u32);
            let track = Track::new(vec![]).unwrap();
            let mut disk =
                Disk::new(dir.path().into(), Some(track), GeotagOptions::default()).unwrap();
            disk.resume("c", &p).await.unwrap();
            disk.write(0, bytes).await.unwrap();
            disk.complete("c", &p).await.unwrap();
            let receipt = disk
                .find(&Identity {
                    camera: "c".into(),
                    photo: p.clone(),
                })
                .unwrap()
                .unwrap();
            assert_eq!(receipt.identity.photo.size, p.size);
            assert_eq!(fs::read(dir.path().join(receipt.output)).unwrap(), bytes);
        });
    }
}

mod geotag_write_test {
    use super::*;
    #[test]
    fn rewritten_size_never_replaces_original_receipt_size() {
        futures_lite::future::block_on(async {
            use fujimod_photo_metadata::{CaptureTime, Location, TrackPoint};
            let dir = tempfile::tempdir().unwrap();
            let bytes = b"\xff\xd8\xff\xd9";
            let photo = Photo {
                filename: "image.jpg".into(),
                capture_date: String::new(),
                size: 4,
            };
            let track = Track::new(vec![TrackPoint {
                unix_seconds: 0,
                nanosecond: 0,
                location: Location {
                    latitude: 10.0,
                    longitude: 20.0,
                    altitude_meters: None,
                },
            }])
            .unwrap();
            let options = GeotagOptions {
                capture_time: Some(
                    CaptureTime::parse("1970:01:01 00:00:00", Some("+00:00"), None).unwrap(),
                ),
                ..Default::default()
            };
            let mut disk = Disk::new(dir.path().into(), Some(track), options).unwrap();
            disk.resume("c", &photo).await.unwrap();
            disk.write(0, bytes).await.unwrap();
            disk.complete("c", &photo).await.unwrap();
            let receipt = disk
                .find(&Identity {
                    camera: "c".into(),
                    photo: photo.clone(),
                })
                .unwrap()
                .unwrap();
            assert_eq!(receipt.identity.photo.size, 4);
            assert!(receipt.size > 4);
            let original_key = key(&receipt.identity).unwrap();
            assert_eq!(
                fs::read(disk.staging.join(format!("{original_key}.part"))).unwrap(),
                bytes
            );
            assert!(disk.saved("c", &photo));
        });
    }
}

mod efficient_receipts_test {
    use super::*;
    #[test]
    fn listing_uses_receipt_size_and_removes_duplicate_original() {
        futures_lite::future::block_on(async {
            let directory = tempfile::tempdir().unwrap();
            let photo = Photo {
                filename: "photo.jpg".into(),
                capture_date: String::new(),
                size: 3,
            };
            let id = Identity {
                camera: "camera".into(),
                photo: photo.clone(),
            };
            let k = key(&id).unwrap();
            let mut disk =
                Disk::new(directory.path().into(), None, GeotagOptions::default()).unwrap();
            disk.resume("camera", &photo).await.unwrap();
            disk.write(0, b"abc").await.unwrap();
            disk.complete("camera", &photo).await.unwrap();
            assert!(!disk.staging.join(format!("{k}.part")).exists());
            assert!(!disk.staging.join(format!("{k}.json")).exists());
            let receipt = disk.find(&id).unwrap().unwrap();
            assert_eq!(receipt.sha256, digest(b"abc"));
            // Listing intentionally does not rehash unchanged-size files. A
            // full digest comparison is reserved for publication conflicts.
            fs::write(disk.root.join(&receipt.output), b"xyz").unwrap();
            assert!(disk.saved("camera", &photo));
            fs::write(disk.root.join(&receipt.output), b"longer").unwrap();
            assert!(!disk.saved("camera", &photo));
        });
    }
}
