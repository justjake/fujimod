use fujimod::camera::{
    selection::{Action, Bridge, Item, Page, Picker, Responder},
    wireless::{Error, Photo},
};
use futures_lite::future::{block_on, poll_once};
use std::sync::{Arc, Mutex};

fn page(index: u32) -> Page {
    Page {
        camera: "synthetic camera".into(),
        offered: 2,
        index,
        pages: 2,
        items: vec![Item {
            handle: index + 1,
            photo: Photo {
                filename: "test.jpg".into(),
                capture_date: "20260101T000000Z".into(),
                size: 4,
            },
            saved: false,
            selected: false,
        }],
        selected: 0,
        selected_bytes: 0,
    }
}

#[test]
fn synchronous_reply_uses_owned_snapshot_and_debug_is_redacted() {
    block_on(async {
        let mut bridge = Bridge::new(|mut snapshot: Page, response: Responder| {
            assert_eq!(snapshot.index, 1);
            snapshot.items.clear();
            assert!(!format!("{response:?}").contains("synthetic"));
            response.respond(Action::Toggle(2)).unwrap();
        });
        assert!(!format!("{bridge:?}").contains("synthetic"));
        let original = page(1);
        assert!(matches!(
            bridge.choose(&original).await.unwrap(),
            Action::Toggle(2)
        ));
        assert_eq!(original.items.len(), 1);
    });
}

#[test]
fn dropped_responder_cancels_and_late_reply_cannot_reach_next_page_or_offer() {
    block_on(async {
        let replies = Arc::new(Mutex::new(Vec::new()));
        let output = replies.clone();
        let mut bridge = Bridge::new(move |page: Page, responder| {
            output.lock().unwrap().push((page, responder))
        });
        let first = page(0);
        let mut pending = Box::pin(bridge.choose(&first));
        assert!(poll_once(&mut pending).await.is_none());
        let (_, old) = replies.lock().unwrap().pop().unwrap();
        drop(pending);
        let mut second = page(1);
        second.camera = "different offer".into();
        let mut pending = Box::pin(bridge.choose(&second));
        assert!(poll_once(&mut pending).await.is_none());
        assert!(matches!(
            old.respond(Action::Download),
            Err(Action::Download)
        ));
        assert!(poll_once(&mut pending).await.is_none());
        let (snapshot, response) = replies.lock().unwrap().pop().unwrap();
        assert_eq!(snapshot.camera, second.camera);
        drop(response);
        assert!(matches!(pending.await, Err(Error::Canceled)));
        drop(bridge);
        let mut bridge = Bridge::new(|_: Page, response: Responder| {
            drop(response);
        });
        assert!(matches!(bridge.choose(&first).await, Err(Error::Canceled)));
    });
}

#[test]
fn delayed_reply_wakes_waiter_and_thumbnails_are_separate_and_borrowed() {
    block_on(async {
        let slot = Arc::new(Mutex::new(None));
        let output = slot.clone();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let items = seen.clone();
        let mut bridge =
            Bridge::new(move |_: Page, responder| *output.lock().unwrap() = Some(responder))
                .with_items(move |camera, index, item, bytes| {
                    assert_eq!(camera, "synthetic camera");
                    items
                        .lock()
                        .unwrap()
                        .push((index, item.handle, bytes.map(<[u8]>::to_vec)));
                    if item.saved {
                        Err(Error::Canceled)
                    } else {
                        Ok(())
                    }
                });
        let p = page(0);
        bridge
            .item(&p.camera, 0, &p.items[0], Some(b"preview"))
            .unwrap();
        bridge.item(&p.camera, 0, &p.items[0], None).unwrap();
        assert_eq!(
            seen.lock().unwrap().as_slice(),
            &[(0, 1, Some(b"preview".to_vec())), (0, 1, None)]
        );
        let mut saved = p.items[0].clone();
        saved.saved = true;
        assert!(matches!(
            bridge.item(&p.camera, 0, &saved, None),
            Err(Error::Canceled)
        ));
        let mut waiting = Box::pin(bridge.choose(&p));
        assert!(poll_once(&mut waiting).await.is_none());
        let reply = slot.lock().unwrap().take().unwrap();
        std::thread::spawn(move || reply.respond(Action::Done).unwrap())
            .join()
            .unwrap();
        assert!(matches!(waiting.await.unwrap(), Action::Done));
    });
}

#[test]
fn queued_app_worker_handles_abandoned_request_then_new_pages() {
    // The wire-level receiver harness lives in fuji-wireless/tests/selection.rs.
    // Exercise the app queue boundary here without duplicating that protocol fixture.
    let (requests, app_requests) = std::sync::mpsc::channel::<(Page, Responder)>();
    let (release_old, old_released) = std::sync::mpsc::channel();
    let worker = std::thread::spawn(move || {
        let (old_page, old_reply) = app_requests.recv().unwrap();
        assert_eq!(old_page.camera, "abandoned offer");
        old_released.recv().unwrap();
        assert!(matches!(
            old_reply.respond(Action::Download),
            Err(Action::Download)
        ));
        for (index, action) in [(0, Action::Next), (1, Action::Previous), (0, Action::Done)] {
            let (snapshot, reply) = app_requests.recv().unwrap();
            assert_eq!(snapshot.camera, "synthetic camera");
            assert_eq!(snapshot.index, index);
            assert_eq!(snapshot.items[0].handle, index + 1);
            reply.respond(action).unwrap();
        }
        assert!(app_requests.recv().is_err());
    });
    block_on(async {
        let mut bridge = Bridge::new(move |snapshot, reply| {
            requests.send((snapshot, reply)).unwrap();
        });
        let mut abandoned = page(0);
        abandoned.camera = "abandoned offer".into();
        let mut waiting = Box::pin(bridge.choose(&abandoned));
        assert!(poll_once(&mut waiting).await.is_none());
        drop(waiting);
        release_old.send(()).unwrap();
        assert!(matches!(
            bridge.choose(&page(0)).await.unwrap(),
            Action::Next
        ));
        assert!(matches!(
            bridge.choose(&page(1)).await.unwrap(),
            Action::Previous
        ));
        assert!(matches!(
            bridge.choose(&page(0)).await.unwrap(),
            Action::Done
        ));
        drop(bridge);
    });
    worker.join().unwrap();
}
