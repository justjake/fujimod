//! Synthetic PC AUTO SAVE sessions with fragmented byte streams and exact wire assertions.
use fujimod_fuji_wireless::{
    self as wireless, Photo,
    import::{Destination, Progress},
    selection::{Action, Item, Limits, Page, Picker},
};
use fujimod_ptp::{Session, StreamTransport};
use futures_lite::{
    future::block_on,
    io::{AsyncRead, AsyncWrite},
};
use std::{
    collections::VecDeque,
    io,
    pin::Pin,
    sync::{Arc, Mutex},
    task::{Context, Poll},
};

#[derive(Default)]
struct Wire {
    replies: VecDeque<u8>,
    expected: VecDeque<u8>,
}
struct Camera(Arc<Mutex<Wire>>);
impl AsyncRead for Camera {
    fn poll_read(
        self: Pin<&mut Self>,
        _: &mut Context<'_>,
        out: &mut [u8],
    ) -> Poll<io::Result<usize>> {
        let mut wire = self.0.lock().unwrap();
        let n = out.len().min(3).min(wire.replies.len());
        for b in &mut out[..n] {
            *b = wire.replies.pop_front().unwrap();
        }
        Poll::Ready(Ok(n))
    }
}
impl AsyncWrite for Camera {
    fn poll_write(
        self: Pin<&mut Self>,
        _: &mut Context<'_>,
        bytes: &[u8],
    ) -> Poll<io::Result<usize>> {
        let mut wire = self.0.lock().unwrap();
        let n = bytes.len().min(5);
        for b in &bytes[..n] {
            assert_eq!(
                wire.expected.pop_front(),
                Some(*b),
                "unexpected command/data byte"
            );
        }
        Poll::Ready(Ok(n))
    }
    fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }
    fn poll_close(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }
}
fn packet(kind: u16, code: u16, tid: u32, body: &[u8]) -> Vec<u8> {
    let mut b = ((12 + body.len()) as u32).to_le_bytes().to_vec();
    b.extend(kind.to_le_bytes());
    b.extend(code.to_le_bytes());
    b.extend(tid.to_le_bytes());
    b.extend(body);
    b
}
#[derive(Default)]
struct Script {
    wire: Wire,
    tid: u32,
}
impl Script {
    fn call(
        &mut self,
        code: u16,
        params: &[u32],
        write: Option<&[u8]>,
        reply: Option<&[u8]>,
        response: u16,
    ) {
        self.tid += 1;
        let args: Vec<u8> = params.iter().flat_map(|v| v.to_le_bytes()).collect();
        self.wire.expected.extend(packet(1, code, self.tid, &args));
        if let Some(bytes) = write {
            self.wire.expected.extend(packet(2, code, self.tid, bytes));
        }
        if let Some(bytes) = reply {
            self.wire.replies.extend(packet(2, code, self.tid, bytes));
        }
        self.wire.replies.extend(packet(3, response, self.tid, &[]));
    }
    fn set(&mut self, code: u16, value: &[u8]) {
        self.call(0x1016, &[u32::from(code)], Some(value), None, 0x2001)
    }
    fn get(&mut self, code: u16, value: &[u8]) {
        self.call(0x1015, &[u32::from(code)], None, Some(value), 0x2001)
    }
    fn begin(count: u32) -> Self {
        let mut s = Self::default();
        let mut events = 2u16.to_le_bytes().to_vec();
        for (code, value) in [(wireless::CAMERA_STATE, 3), (wireless::OBJECT_COUNT, count)] {
            events.extend(code.to_le_bytes());
            events.extend(value.to_le_bytes());
        }
        s.get(wireless::EVENTS, &events);
        s.set(wireless::CLIENT_STATE, &3u16.to_le_bytes());
        s.get(wireless::EVENTS, &[0, 0]);
        s.get(wireless::AUTOSAVE_VERSION, &2u32.to_le_bytes());
        s.set(wireless::AUTOSAVE_VERSION, &2u32.to_le_bytes());
        s.set(wireless::CORRECT_FILE_SIZE, &1u16.to_le_bytes());
        s
    }
    fn info(&mut self, handle: u32, identity: u32, thumb: bool) {
        self.call(
            0x1008,
            &[handle],
            None,
            Some(&info(identity, thumb)),
            0x2001,
        )
    }
    fn progress(&mut self, text: &str) {
        let mut value = vec![];
        fujimod_ptp::write_string(&mut value, text);
        self.set(wireless::PROGRESS, &value)
    }
    fn part(&mut self, handle: u32, offset: u32, bytes: &[u8]) {
        self.call(
            0x101b,
            &[handle, offset, wireless::PART],
            None,
            Some(bytes),
            0x2001,
        )
    }
    fn finish(&mut self, abort: Option<&str>) {
        if let Some(text) = abort {
            self.progress(text)
        }
        self.set(wireless::CORRECT_FILE_SIZE, &0u16.to_le_bytes());
        self.call(0x1003, &[], None, None, 0x2001);
        self.wire.expected.extend(fujimod_ptp::END);
    }
    fn session(self) -> (wireless::Connection<Camera>, Arc<Mutex<Wire>>) {
        let wire = Arc::new(Mutex::new(self.wire));
        (
            Session::attached(StreamTransport::new(Camera(wire.clone())), 1),
            wire,
        )
    }
}
fn exhausted(wire: Arc<Mutex<Wire>>) {
    let wire = wire.lock().unwrap();
    assert!(
        wire.expected.is_empty(),
        "missing outgoing bytes: {:?}",
        wire.expected
    );
    assert!(wire.replies.is_empty(), "unconsumed replies");
}
fn photo(id: u32) -> Photo {
    Photo {
        filename: format!("DSCF{id:04}.JPG"),
        capture_date: format!("202612{id:02}T120000"),
        size: 4,
    }
}
fn info(id: u32, thumb: bool) -> Vec<u8> {
    let p = photo(id);
    let mut b = vec![0; 52];
    b[4..6].copy_from_slice(&0x3801u16.to_le_bytes());
    b[8..12].copy_from_slice(&p.size.to_le_bytes());
    if thumb {
        b[12..14].copy_from_slice(&0x3801u16.to_le_bytes());
        b[14..18].copy_from_slice(&4u32.to_le_bytes());
    }
    for text in [&p.filename, &p.capture_date, "", ""] {
        fujimod_ptp::write_string(&mut b, text);
    }
    b
}
#[derive(Default)]
struct Store {
    saved: Vec<Photo>,
    completed: Vec<Photo>,
    writes: Vec<(u32, Vec<u8>)>,
    resume: u32,
}
impl Destination for Store {
    fn saved(&self, camera: &str, p: &Photo) -> bool {
        assert_eq!(camera, "CAMERA");
        self.saved.contains(p)
    }
    async fn resume(&mut self, camera: &str, _: &Photo) -> wireless::Result<u32> {
        assert_eq!(camera, "CAMERA");
        Ok(self.resume)
    }
    async fn write(&mut self, at: u32, b: &[u8]) -> wireless::Result<()> {
        self.writes.push((at, b.to_vec()));
        Ok(())
    }
    async fn complete(&mut self, camera: &str, p: &Photo) -> wireless::Result<()> {
        assert_eq!(camera, "CAMERA");
        self.completed.push(p.clone());
        Ok(())
    }
}
struct Choose {
    actions: VecDeque<wireless::Result<Action>>,
    pages: Vec<Page>,
    items: Vec<(u32, u32, bool)>,
}
impl Choose {
    fn new(actions: Vec<Action>) -> Self {
        Self {
            actions: actions.into_iter().map(Ok).collect(),
            pages: vec![],
            items: vec![],
        }
    }
}
impl Picker for Choose {
    fn item(
        &mut self,
        camera: &str,
        page: u32,
        item: &Item,
        thumbnail: Option<&[u8]>,
    ) -> wireless::Result<()> {
        assert_eq!(camera, "CAMERA");
        if let Some(bytes) = thumbnail {
            assert_eq!(bytes, [0xff, 0xd8, 0xff, 0xd9]);
        }
        self.items.push((page, item.handle, thumbnail.is_some()));
        Ok(())
    }
    async fn choose(&mut self, page: &Page) -> wireless::Result<Action> {
        assert_eq!(page.camera, "CAMERA");
        self.pages.push(page.clone());
        self.actions.pop_front().expect("unexpected chooser call")
    }
}
fn limits() -> Limits {
    Limits {
        page_size: 2,
        max_thumbnail_bytes: 0,
        ..Default::default()
    }
}

#[test]
fn pages_toggle_download_newest_first_exclude_receipts_and_resume() {
    block_on(async {
        let mut script = Script::begin(3);
        script.info(3, 3, false);
        script.info(2, 2, false);
        script.info(1, 1, false);
        script.info(3, 3, false);
        script.info(2, 2, false);
        script.progress("0/2");
        for id in [3, 1] {
            script.info(id, id, false);
            script.part(id, 2, &[id as u8, 9]);
            script.progress(if id == 3 { "1/2" } else { "2/2" });
        }
        script.finish(None);
        let (session, wire) = script.session();
        let mut store = Store {
            saved: vec![photo(2)],
            resume: 2,
            ..Default::default()
        };
        let mut picker = Choose::new(vec![
            Action::Toggle(3),
            Action::Next,
            Action::Toggle(1),
            Action::Previous,
            Action::Download,
        ]);
        let mut updates = vec![];
        let result = wireless::import::receive_with_picker(
            session,
            "CAMERA",
            &mut store,
            limits(),
            &mut picker,
            |p| {
                updates.push(p);
                true
            },
        )
        .await
        .unwrap();
        assert_eq!(
            result,
            Progress {
                offered: 3,
                total: 2,
                saved: 2,
                bytes: 4,
                size: 4
            }
        );
        assert_eq!(store.completed, [photo(3), photo(1)]);
        assert_eq!(store.writes, [(2, vec![3, 9]), (2, vec![1, 9])]);
        assert_eq!(
            picker.pages.iter().map(|p| p.index).collect::<Vec<_>>(),
            [0, 0, 1, 1, 0]
        );
        assert_eq!(
            picker.pages[0]
                .items
                .iter()
                .map(|i| i.handle)
                .collect::<Vec<_>>(),
            [3, 2]
        );
        assert!(picker.pages[0].items[1].saved);
        assert_eq!(picker.pages[4].selected, 2);
        assert_eq!(picker.pages[4].selected_bytes, 8);
        assert!(updates.iter().any(|p| p.saved == 1));
        exhausted(wire);
    });
}
#[test]
fn done_finishes_without_download_and_thumbnail_refusal_is_optional() {
    block_on(async {
        let mut script = Script::begin(1);
        script.info(1, 1, true);
        script.call(0x100a, &[1], None, None, 0x2005);
        script.progress("0/0");
        script.finish(None);
        let (session, wire) = script.session();
        let mut picker = Choose::new(vec![Action::Done]);
        let mut store = Store::default();
        let mut limits = limits();
        limits.max_thumbnail_bytes = 4;
        let result = wireless::import::receive_with_picker(
            session,
            "CAMERA",
            &mut store,
            limits,
            &mut picker,
            |_| true,
        )
        .await
        .unwrap();
        assert_eq!(result.saved, 0);
        assert_eq!(result.total, 0);
        assert!(store.writes.is_empty());
        assert_eq!(picker.items, [(0, 1, false)]);
        exhausted(wire);
    });
}
#[test]
fn chooser_cancel_aborts_and_stale_download_identity_is_rejected() {
    block_on(async {
        for stale in [false, true] {
            let mut script = Script::begin(1);
            script.info(1, 1, false);
            if stale {
                script.progress("0/1");
                script.info(1, 9, false);
            }
            script.finish(Some(if stale { "0/1:ERR(-1)" } else { "0/0:ERR(-1)" }));
            let (session, wire) = script.session();
            let mut picker = Choose::new(if stale {
                vec![Action::Toggle(1), Action::Download]
            } else {
                vec![]
            });
            if !stale {
                picker.actions.push_back(Err(wireless::Error::Canceled));
            }
            let mut store = Store::default();
            let result = wireless::import::receive_with_picker(
                session,
                "CAMERA",
                &mut store,
                limits(),
                &mut picker,
                |_| true,
            )
            .await;
            if stale {
                assert!(matches!(result, Err(wireless::Error::Protocol(_))));
            } else {
                assert!(matches!(result, Err(wireless::Error::Canceled)));
            }
            assert!(store.writes.is_empty());
            assert!(store.completed.is_empty());
            exhausted(wire);
        }
    });
}
#[test]
fn selecting_saved_unknown_or_over_budget_items_aborts() {
    block_on(async {
        for case in 0..3 {
            let mut script = Script::begin(1);
            script.info(1, 1, false);
            script.finish(Some("0/0:ERR(-1)"));
            let (session, wire) = script.session();
            let mut picker = Choose::new(vec![Action::Toggle(if case == 1 { 999 } else { 1 })]);
            let mut store = Store::default();
            if case == 0 {
                store.saved.push(photo(1));
            }
            let mut limits = limits();
            if case == 2 {
                limits.max_total_bytes = 3;
            }
            assert!(
                wireless::import::receive_with_picker(
                    session,
                    "CAMERA",
                    &mut store,
                    limits,
                    &mut picker,
                    |_| true
                )
                .await
                .is_err()
            );
            assert!(store.writes.is_empty());
            exhausted(wire);
        }
    });
}

#[test]
fn jpeg_thumbnail_is_delivered_and_oversized_or_saved_previews_are_skipped() {
    block_on(async {
        for case in 0..3 {
            let mut script = Script::begin(1);
            let mut metadata = info(1, true);
            if case == 1 {
                metadata[14..18].copy_from_slice(&5u32.to_le_bytes());
            }
            script.call(0x1008, &[1], None, Some(&metadata), 0x2001);
            if case == 0 {
                script.call(0x100a, &[1], None, Some(&[0xff, 0xd8, 0xff, 0xd9]), 0x2001);
            }
            script.progress("0/0");
            script.finish(None);
            let (session, wire) = script.session();
            let mut picker = Choose::new(vec![Action::Done]);
            let mut store = Store::default();
            if case == 2 {
                store.saved.push(photo(1));
            }
            let mut bounds = limits();
            bounds.max_thumbnail_bytes = 4;
            let result = wireless::import::receive_with_picker(
                session,
                "CAMERA",
                &mut store,
                bounds,
                &mut picker,
                |_| true,
            )
            .await
            .unwrap();
            assert_eq!(result.total, 0);
            assert_eq!(picker.items, [(0, 1, case == 0)]);
            assert_eq!(picker.pages[0].items[0].saved, case == 2);
            assert!(store.writes.is_empty());
            exhausted(wire);
        }
    });
}

#[test]
fn zero_offer_finishes_without_presenting_a_page() {
    block_on(async {
        let mut script = Script::begin(0);
        script.progress("0/0");
        script.finish(None);
        let (session, wire) = script.session();
        let mut picker = Choose::new(vec![]);
        let mut store = Store::default();
        let result = wireless::import::receive_with_picker(
            session,
            "CAMERA",
            &mut store,
            limits(),
            &mut picker,
            |_| true,
        )
        .await
        .unwrap();
        assert_eq!(result, Progress::default());
        assert!(picker.items.is_empty());
        assert!(picker.pages.is_empty());
        assert!(store.completed.is_empty());
        exhausted(wire);
    });
}

#[test]
fn duplicate_receipt_and_selected_count_cap_abort_before_download() {
    block_on(async {
        for duplicate in [false, true] {
            let mut script = Script::begin(2);
            script.info(2, 2, false);
            script.info(1, if duplicate { 2 } else { 1 }, false);
            script.finish(Some("0/0:ERR(-1)"));
            let (session, wire) = script.session();
            let mut picker = Choose::new(vec![Action::Toggle(2), Action::Toggle(1)]);
            let mut store = Store::default();
            let mut bounds = limits();
            if !duplicate {
                bounds.max_selected = 1;
            }
            let result = wireless::import::receive_with_picker(
                session,
                "CAMERA",
                &mut store,
                bounds,
                &mut picker,
                |_| true,
            )
            .await;
            let Err(wireless::Error::Protocol(message)) = result else {
                panic!("expected selection refusal")
            };
            assert!(message.contains(if duplicate {
                "share a receipt"
            } else {
                "item limit"
            }));
            assert_eq!(picker.pages[1].selected, 1);
            assert_eq!(picker.pages[1].selected_bytes, 4);
            assert!(store.writes.is_empty());
            assert!(store.completed.is_empty());
            exhausted(wire);
        }
    });
}

#[test]
fn excess_offer_aborts_before_metadata_or_chooser() {
    block_on(async {
        for offered in [3, u32::MAX] {
            let mut script = Script::begin(offered);
            script.finish(Some("0/0:ERR(-1)"));
            let (session, wire) = script.session();
            let mut picker = Choose::new(vec![]);
            let mut store = Store::default();
            let mut bounds = limits();
            bounds.max_offered = 2;
            let result = wireless::import::receive_with_picker(
                session,
                "CAMERA",
                &mut store,
                bounds,
                &mut picker,
                |_| true,
            )
            .await;
            assert!(matches!(result, Err(wireless::Error::Protocol(_))));
            assert!(picker.items.is_empty());
            assert!(picker.pages.is_empty());
            assert!(store.writes.is_empty());
            exhausted(wire);
        }
    });
}

fn with_embedded_thumbnail() -> Vec<u8> {
    // APP1 with an empty IFD0 pointing at two LONG entries in IFD1.
    let mut b = b"\xff\xd8\xff\xe1\x00\x38Exif\0\0II*\0\x08\0\0\0\0\0\x0e\0\0\0\x02\0".to_vec();
    for (tag, value) in [(0x0201u16, 44u32), (0x0202, 4)] {
        b.extend(tag.to_le_bytes());
        b.extend([4, 0, 1, 0, 0, 0]);
        b.extend(value.to_le_bytes());
    }
    b.extend([0, 0, 0, 0, 255, 216, 255, 217, 255, 217]);
    b
}

#[test]
fn previews_borrow_original_bytes_without_additional_camera_reads() {
    block_on(async {
        for (resume, chunk, malformed) in [
            (0, 100, false),
            (0, 3, false),
            (2, 100, false),
            (0, 100, true),
        ] {
            let mut bytes = with_embedded_thumbnail();
            if malformed {
                bytes[56] = 0;
            }
            let mut photo = photo(1);
            photo.size = bytes.len() as u32;
            let mut metadata = info(1, true);
            metadata[8..12].copy_from_slice(&photo.size.to_le_bytes());
            let mut script = Script::begin(1);
            script.call(0x1008, &[1], None, Some(&metadata), 0x2001);
            script.progress("0/1");
            script.call(0x1008, &[1], None, Some(&metadata), 0x2001);
            for (i, part) in bytes[resume..].chunks(chunk).enumerate() {
                script.part(1, (resume + i * chunk) as u32, part);
            }
            script.progress("1/1");
            script.finish(None);
            let (session, wire) = script.session();
            let mut store = Store {
                resume: resume as u32,
                ..Default::default()
            };
            let mut count = 0;
            let mut target =
                wireless::import::Previews::new(&mut store, |camera, original, jpeg| {
                    assert_eq!(camera, "CAMERA");
                    assert_eq!(original, &photo);
                    assert_eq!(jpeg, [255, 216, 255, 217]);
                    count += 1;
                });
            let result = wireless::import::receive(session, "CAMERA", &mut target, |_| true)
                .await
                .unwrap();
            assert_eq!(result.saved, 1);
            assert_eq!(count, usize::from(resume == 0 && !malformed));
            assert_eq!(store.completed, [photo]);
            assert_eq!(
                store
                    .writes
                    .into_iter()
                    .flat_map(|(_, b)| b)
                    .collect::<Vec<_>>(),
                bytes[resume..]
            );
            exhausted(wire);
        }
    });
}
