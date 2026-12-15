use fujimod_fuji_wireless::{
    Photo,
    import::Destination,
    storage::{Disk, Tagging},
};
use fujimod_photo_metadata::{CaptureTime, GeotagOptions, Location, Track, TrackPoint};
use futures_lite::future::block_on;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
fn photo(name: &str, size: u32) -> Photo {
    Photo {
        filename: name.into(),
        capture_date: "20260101T000000".into(),
        size,
    }
}
fn stage_file(root: &Path, suffix: &str) -> PathBuf {
    let matches: Vec<_> = fs::read_dir(root.join(".fujimod-import"))
        .unwrap()
        .map(|p| p.unwrap().path())
        .filter(|p| p.file_name().unwrap().to_string_lossy().ends_with(suffix))
        .collect();
    assert_eq!(matches.len(), 1, "{matches:?}");
    matches[0].clone()
}
#[test]
fn single_writer_lock_releases_on_drop() {
    let dir = tempfile::tempdir().unwrap();
    let first = Disk::open(dir.path()).unwrap();
    assert!(Disk::open(dir.path()).is_err());
    drop(first);
    assert!(Disk::open(dir.path()).is_ok());
}
#[test]
fn failed_checkpoint_retries_without_double_hashing_and_reopens_verified_prefix() {
    block_on(async {
        for reopen in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let p = photo("a.jpg", 6);
            let mut disk = Disk::open(dir.path()).unwrap();
            disk.resume("camera", &p).await.unwrap();
            disk.write(0, b"abc").await.unwrap();
            let checkpoint = stage_file(dir.path(), ".json");
            let saved = fs::read(&checkpoint).unwrap();
            fs::remove_file(&checkpoint).unwrap();
            fs::create_dir(&checkpoint).unwrap();
            assert!(disk.write(3, b"def").await.is_err());
            assert!(disk.complete("camera", &p).await.is_err());
            fs::remove_dir(&checkpoint).unwrap();
            fs::write(&checkpoint, saved).unwrap();
            if reopen {
                drop(disk);
                disk = Disk::open(dir.path()).unwrap();
                assert_eq!(disk.resume("camera", &p).await.unwrap(), 3);
                assert_eq!(
                    fs::metadata(stage_file(dir.path(), ".part")).unwrap().len(),
                    3
                );
            }
            // In-place retry must not count the failed chunk twice. Reopening
            // must instead discard that chunk using the durable checkpoint.
            disk.write(3, b"def").await.unwrap();
            disk.complete("camera", &p).await.unwrap();
            let publication = disk.lookup("camera", &p).unwrap().unwrap();
            assert_eq!(fs::read(publication.path).unwrap(), b"abcdef");
            assert_eq!(
                publication.sha256,
                "bef57ec7f53a6d40beb640a780a639c83bc29ac8a9816f1fc6c5c6dcd93c4721"
            );
        }
    });
}
#[test]
fn lookup_validates_marker_identity_size_and_missing_outputs() {
    block_on(async {
        let dir = tempfile::tempdir().unwrap();
        let p = photo("../../a.jpg", 3);
        let mut disk = Disk::open(dir.path()).unwrap();
        assert!(disk.lookup("camera", &p).unwrap().is_none());
        disk.resume("camera", &p).await.unwrap();
        disk.write(0, b"abc").await.unwrap();
        disk.complete("camera", &p).await.unwrap();
        let publication = disk.lookup("camera", &p).unwrap().unwrap();
        assert_eq!(publication.path.parent(), Some(dir.path()));
        assert!(disk.lookup("other-camera", &p).unwrap().is_none());
        assert!(disk.resume("camera", &p).await.is_err());
        let receipt = stage_file(dir.path(), ".saved.json");
        let record = fs::read(&receipt).unwrap();
        fs::write(&receipt, b"not JSON").unwrap();
        assert!(disk.lookup("camera", &p).is_err());
        assert!(!disk.saved("camera", &p));
        let mut forged: serde_json::Value = serde_json::from_slice(&record).unwrap();
        forged["output"] = serde_json::json!("../outside.jpg");
        fs::write(&receipt, serde_json::to_vec(&forged).unwrap()).unwrap();
        assert!(disk.lookup("camera", &p).is_err());
        fs::write(&receipt, &record).unwrap();
        fs::write(&publication.path, b"different size").unwrap();
        assert!(disk.lookup("camera", &p).is_err());
        // Lookup deliberately does not claim to rehash same-size output contents.
        fs::write(&publication.path, b"xyz").unwrap();
        assert!(disk.lookup("camera", &p).unwrap().is_some());
        fs::remove_file(&publication.path).unwrap();
        assert!(disk.lookup("camera", &p).unwrap().is_none());
    });
}
#[cfg(unix)]
#[test]
fn linked_partial_files_never_modify_the_external_file() {
    block_on(async {
        use std::os::unix::fs::symlink;
        for hard in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let victim = tempfile::NamedTempFile::new().unwrap();
            fs::write(victim.path(), b"keep this").unwrap();
            let p = photo("a.jpg", 3);
            let mut disk = Disk::open(dir.path()).unwrap();
            disk.resume("camera", &p).await.unwrap();
            let part = stage_file(dir.path(), ".part");
            drop(disk);
            fs::remove_file(&part).unwrap();
            if hard {
                fs::hard_link(victim.path(), &part).unwrap();
            } else {
                symlink(victim.path(), &part).unwrap();
            }
            let mut disk = Disk::open(dir.path()).unwrap();
            assert!(disk.resume("camera", &p).await.is_err());
            assert_eq!(fs::read(victim.path()).unwrap(), b"keep this");
        }
    });
}
#[cfg(unix)]
#[test]
fn symlinked_stage_receipt_and_output_are_rejected() {
    block_on(async {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        symlink(outside.path(), dir.path().join(".fujimod-import")).unwrap();
        assert!(Disk::open(dir.path()).is_err());
        fs::remove_file(dir.path().join(".fujimod-import")).unwrap();
        let mut disk = Disk::open(dir.path()).unwrap();
        let p = photo("a.jpg", 3);
        disk.resume("camera", &p).await.unwrap();
        disk.write(0, b"abc").await.unwrap();
        disk.complete("camera", &p).await.unwrap();
        let output = disk.lookup("camera", &p).unwrap().unwrap().path;
        let receipt = stage_file(dir.path(), ".saved.json");
        let marker = outside.path().join("marker");
        fs::rename(&receipt, &marker).unwrap();
        symlink(&marker, &receipt).unwrap();
        assert!(disk.lookup("camera", &p).is_err());
        fs::remove_file(&receipt).unwrap();
        fs::rename(&marker, &receipt).unwrap();
        let target = outside.path().join("output");
        fs::rename(&output, &target).unwrap();
        symlink(&target, &output).unwrap();
        assert!(disk.lookup("camera", &p).is_err());
        assert_eq!(fs::read(target).unwrap(), b"abc");
    });
}
fn track() -> Track {
    Track::new(vec![TrackPoint {
        unix_seconds: 0,
        nanosecond: 0,
        location: Location {
            latitude: 10.0,
            longitude: 20.0,
            altitude_meters: None,
        },
    }])
    .unwrap()
}
#[test]
fn publication_callback_reports_disabled_limit_skip_written_and_unsupported() {
    block_on(async {
        for mode in 0..5 {
            let dir = tempfile::tempdir().unwrap();
            let events = Arc::new(Mutex::new(vec![]));
            let captured = events.clone();
            let mut disk = Disk::open(dir.path()).unwrap();
            if mode > 0 {
                let options = if mode == 3 {
                    GeotagOptions {
                        capture_time: Some(
                            CaptureTime::parse("1970:01:01 00:00:00", Some("+00:00"), None)
                                .unwrap(),
                        ),
                        ..Default::default()
                    }
                } else {
                    GeotagOptions::default()
                };
                disk = disk.with_geotagging(track(), options, if mode == 1 { 3 } else { 4 });
            }
            disk = disk.on_published(move |publication, tagging| {
                assert!(publication.path.is_file());
                captured
                    .lock()
                    .unwrap()
                    .push((publication.clone(), tagging.clone()));
            });
            let p = photo(if mode == 4 { "a.bin" } else { "a.jpg" }, 4);
            let bytes = b"\xff\xd8\xff\xd9";
            disk.resume("camera", &p).await.unwrap();
            disk.write(0, bytes).await.unwrap();
            disk.complete("camera", &p).await.unwrap();
            assert!(disk.saved("camera", &p));
            assert!(disk.resume("camera", &p).await.is_err());
            assert!(disk.complete("camera", &p).await.is_err());
            let events = events.lock().unwrap();
            assert_eq!(events.len(), 1);
            let (publication, tagging) = &events[0];
            assert_eq!(publication.photo.size, 4);
            match mode {
                0 => assert_eq!(*tagging, Tagging::Disabled),
                1 => assert_eq!(*tagging, Tagging::AboveLimit),
                2 => assert!(matches!(tagging, Tagging::Skipped(_))),
                3 => {
                    assert_eq!(*tagging, Tagging::Written);
                    assert!(publication.size > 4);
                    assert_eq!(fs::read(stage_file(dir.path(), ".part")).unwrap(), bytes);
                }
                _ => assert_eq!(*tagging, Tagging::UnsupportedExtension),
            }
            if mode != 3 {
                assert_eq!(fs::read(&publication.path).unwrap(), bytes);
            }
        }
    });
}
