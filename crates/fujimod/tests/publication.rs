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
