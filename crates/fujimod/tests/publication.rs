#![cfg(any(unix, windows))]
use fujimod::camera::{
    publication::{Bridge, Decision, Pending, Publisher, Request, Responder},
    wireless::{Error, Photo, storage::Publication},
};
use futures_lite::future::{block_on, poll_once};

fn request(attempt: u64) -> Request {
    let photo = Photo {
        filename: "synthetic.jpg".into(),
        capture_date: "20260101T000000Z".into(),
        size: 4,
    };
    Request {
        file: Publication {
            camera: "synthetic camera".into(),
            photo: photo.clone(),
            path: "synthetic.jpg".into(),
            size: 4,
            sha256: "00".repeat(32),
        },
        pending: Pending {
            camera: "synthetic camera".into(),
            photo,
            attempt,
        },
    }
}

#[test]
fn immediate_decision_and_dropped_responder() {
    block_on(async {
        let mut bridge = Bridge::new(|request: Request, reply: Responder| {
            assert_eq!(request.pending.attempt, 1);
            assert_eq!(format!("{reply:?}"), "Responder { .. }");
            reply.respond(Decision::Saved).unwrap();
        });
        assert_eq!(format!("{bridge:?}"), "Bridge { .. }");
        assert!(matches!(
            bridge.publish(request(1)).await.unwrap(),
            Decision::Saved
        ));
        let mut canceled = Bridge::new(|_: Request, reply: Responder| drop(reply));
        assert!(matches!(
            canceled.publish(request(2)).await,
            Err(Error::Canceled)
        ));
    });
}

#[test]
fn queued_worker_cannot_acknowledge_a_later_attempt_with_a_stale_reply() {
    let (sender, requests) = std::sync::mpsc::channel::<(Request, Responder)>();
    let (release, released) = std::sync::mpsc::channel();
    let worker = std::thread::spawn(move || {
        let (first, reply) = requests.recv().unwrap();
        assert_eq!(first.pending.attempt, 1);
        released.recv().unwrap();
        assert!(matches!(
            reply.respond(Decision::Saved),
            Err(Decision::Saved)
        ));
        for (attempt, decision) in [(2, Decision::NotSaved), (3, Decision::Saved)] {
            let (request, reply) = requests.recv().unwrap();
            assert_eq!(request.pending.attempt, attempt);
            assert_eq!(request.file.photo, request.pending.photo);
            reply.respond(decision).unwrap();
        }
        assert!(requests.recv().is_err());
    });
    block_on(async {
        let mut bridge = Bridge::new(move |request, reply| sender.send((request, reply)).unwrap());
        let mut first = Box::pin(bridge.publish(request(1)));
        assert!(poll_once(&mut first).await.is_none());
        drop(first);
        release.send(()).unwrap();
        assert!(matches!(
            bridge.publish(request(2)).await.unwrap(),
            Decision::NotSaved
        ));
        assert!(matches!(
            bridge.publish(request(3)).await.unwrap(),
            Decision::Saved
        ));
        drop(bridge);
    });
    worker.join().unwrap();
}

#[test]
fn platform_receives_geotagged_file_and_acknowledges_original_identity() {
    use fujimod::camera::{
        photo_metadata::{self, GeotagOptions, Location, Track, TrackPoint},
        publication::Library,
        wireless::{import::Destination, storage::Disk},
    };
    let root = tempfile::tempdir().unwrap();
    let location = Location {
        latitude: 10.0,
        longitude: 20.0,
        altitude_meters: None,
    };
    let track = Track::new(vec![TrackPoint {
        unix_seconds: 0,
        nanosecond: 0,
        location,
    }])
    .unwrap();
    let options = GeotagOptions {
        fallback_utc_offset_seconds: Some(0),
        ..Default::default()
    };
    let mut disk = Disk::open(root.path())
        .unwrap()
        .with_geotagging(track, options, 4)
        .with_camera_date_fallback();
    let original = Photo {
        filename: "synthetic.jpg".into(),
        capture_date: "19700101T000000".into(),
        size: 4,
    };
    let mut attempts = 0;
    let bridge = Bridge::new(|request, reply| {
        attempts += 1;
        assert_eq!(request.file.photo, original);
        assert_eq!(request.pending.attempt, attempts);
        let tagged = std::fs::read(request.file.path).unwrap();
        assert_eq!(tagged.len() as u64, request.file.size);
        assert!(tagged.len() > original.size as usize);
        assert_eq!(
            photo_metadata::read(&tagged).unwrap().location().unwrap(),
            Some(location)
        );
        reply
            .respond(if attempts == 1 {
                Decision::NotSaved
            } else {
                Decision::Saved
            })
            .unwrap();
    });
    block_on(async {
        let mut library = Library::new(&mut disk, bridge);
        assert_eq!(library.resume("camera", &original).await.unwrap(), 0);
        library.write(0, b"\xff\xd8\xff\xd9").await.unwrap();
        assert!(library.complete("camera", &original).await.is_err());
        assert!(!library.saved("camera", &original));
        library.publish_local("camera", &original).await.unwrap();
        assert!(library.saved("camera", &original));
    });
    assert_eq!(attempts, 2);
}
