#![cfg(any(unix, windows))]
//! External library publication states, using synthetic local originals.
use fujimod_fuji_wireless::{
    self as wireless, Photo,
    import::Destination,
    storage::{
        Disk,
        library::{Decision, Library, Publisher, Request},
    },
};
use futures_lite::future::{block_on, pending, poll_once};
use std::{
    collections::VecDeque,
    fs,
    path::PathBuf,
    sync::{Arc, Mutex},
};

const CAMERA: &str = "LIBRARY-CAMERA";
const BYTES: &[u8] = b"synthetic-original";
fn photo() -> Photo {
    Photo {
        filename: "DSCF0001.JPG".into(),
        capture_date: "20261212T120000".into(),
        size: BYTES.len() as u32,
    }
}
enum Reply {
    Saved,
    NotSaved,
    Error,
    Pending,
}
#[derive(Debug)]
struct Call {
    attempt: u64,
    path: PathBuf,
}
struct Script {
    replies: VecDeque<Reply>,
    calls: Arc<Mutex<Vec<Call>>>,
}
impl Script {
    fn new(replies: impl IntoIterator<Item = Reply>) -> (Self, Arc<Mutex<Vec<Call>>>) {
        let calls = Arc::new(Mutex::new(vec![]));
        (
            Self {
                replies: replies.into_iter().collect(),
                calls: calls.clone(),
            },
            calls,
        )
    }
}
impl Publisher for Script {
    async fn publish(&mut self, request: Request) -> wireless::Result<Decision> {
        assert_eq!(request.pending.camera, CAMERA);
        assert_eq!(request.pending.photo, photo());
        assert_eq!(request.file.camera, CAMERA);
        assert_eq!(request.file.photo, photo());
        assert_eq!(request.file.size, BYTES.len() as u64);
        assert_eq!(fs::read(&request.file.path).unwrap(), BYTES);
        self.calls.lock().unwrap().push(Call {
            attempt: request.pending.attempt,
            path: request.file.path,
        });
        match self.replies.pop_front().expect("unexpected publication") {
            Reply::Saved => Ok(Decision::Saved),
            Reply::NotSaved => Ok(Decision::NotSaved),
            Reply::Error => Err(wireless::Error::Destination(
                "publisher failed after request".into(),
            )),
            Reply::Pending => pending().await,
        }
    }
}

#[test]
fn success_reloads_and_retains_library_receipt_after_local_file_deletion() {
    block_on(async {
        let root = tempfile::tempdir().unwrap();
        let p = photo();
        let (publisher, calls) = Script::new([Reply::Saved]);
        {
            let mut disk = Disk::open(root.path()).unwrap();
            let mut library = Library::new(&mut disk, publisher);
            assert!(!library.saved(CAMERA, &p));
            assert_eq!(library.resume(CAMERA, &p).await.unwrap(), 0);
            library.write(0, BYTES).await.unwrap();
            library.complete(CAMERA, &p).await.unwrap();
            assert!(library.saved(CAMERA, &p));
            assert!(!library.saved("OTHER-CAMERA", &p));
            assert!(library.pending().unwrap().is_empty());
            assert!(library.publish_local(CAMERA, &p).await.is_err());
        }
        let path = calls.lock().unwrap()[0].path.clone();
        assert_eq!(calls.lock().unwrap().len(), 1);
        fs::remove_file(path).unwrap();
        let mut disk = Disk::open(root.path()).unwrap();
        let (publisher, calls) = Script::new([]);
        let library = Library::new(&mut disk, publisher);
        assert!(library.saved(CAMERA, &p));
        assert!(library.pending().unwrap().is_empty());
        assert!(calls.lock().unwrap().is_empty());
    });
}

#[test]
fn refused_publication_retries_from_complete_local_original_without_camera_bytes() {
    block_on(async {
        let root = tempfile::tempdir().unwrap();
        let p = photo();
        let (publisher, calls) = Script::new([Reply::NotSaved]);
        {
            let mut disk = Disk::open(root.path()).unwrap();
            let mut library = Library::new(&mut disk, publisher);
            library.resume(CAMERA, &p).await.unwrap();
            library.write(0, BYTES).await.unwrap();
            assert!(library.complete(CAMERA, &p).await.is_err());
            assert!(!library.saved(CAMERA, &p));
            assert!(library.pending().unwrap().is_empty());
        }
        let first_attempt = calls.lock().unwrap()[0].attempt;
        let mut disk = Disk::open(root.path()).unwrap();
        let (publisher, calls) = Script::new([Reply::Saved]);
        let mut library = Library::new(&mut disk, publisher);
        assert_eq!(library.resume(CAMERA, &p).await.unwrap(), p.size);
        // No write call: only the already downloaded local original is retried.
        library.complete(CAMERA, &p).await.unwrap();
        assert!(library.saved(CAMERA, &p));
        assert_ne!(calls.lock().unwrap()[0].attempt, first_attempt);
        assert!(library.pending().unwrap().is_empty());
    });
}

#[test]
fn publisher_error_and_dropped_future_require_explicit_resolution_after_reopen() {
    block_on(async {
        for dropped in [false, true] {
            let root = tempfile::tempdir().unwrap();
            let p = photo();
            let (publisher, calls) = Script::new([if dropped {
                Reply::Pending
            } else {
                Reply::Error
            }]);
            {
                let mut disk = Disk::open(root.path()).unwrap();
                let mut library = Library::new(&mut disk, publisher);
                library.resume(CAMERA, &p).await.unwrap();
                library.write(0, BYTES).await.unwrap();
                if dropped {
                    let mut future = Box::pin(library.complete(CAMERA, &p));
                    assert!(poll_once(&mut future).await.is_none());
                    drop(future);
                } else {
                    assert!(library.complete(CAMERA, &p).await.is_err());
                }
                assert!(!library.saved(CAMERA, &p));
                let pending = library.pending().unwrap();
                assert_eq!(pending.len(), 1);
                assert_eq!(pending[0].attempt, calls.lock().unwrap()[0].attempt);
                assert!(library.publish_local(CAMERA, &p).await.is_err());
            }
            let mut disk = Disk::open(root.path()).unwrap();
            let (publisher, calls) = Script::new([Reply::Pending]);
            let mut library = Library::new(&mut disk, publisher);
            let first = library.pending().unwrap().pop().unwrap();
            assert_eq!(first.camera, CAMERA);
            assert_eq!(first.photo, p);
            assert!(library.publish_local(CAMERA, &p).await.is_err());
            assert!(calls.lock().unwrap().is_empty());
            library.resolve(&first, Decision::NotSaved).unwrap();
            assert!(library.pending().unwrap().is_empty());
            let mut future = Box::pin(library.publish_local(CAMERA, &p));
            assert!(poll_once(&mut future).await.is_none());
            drop(future);
            let second = library.pending().unwrap().pop().unwrap();
            assert_ne!(first.attempt, second.attempt);
            assert!(library.resolve(&first, Decision::Saved).is_err());
            assert!(!library.saved(CAMERA, &p));
            assert_eq!(library.pending().unwrap()[0].attempt, second.attempt);
            library.resolve(&second, Decision::Saved).unwrap();
            assert!(library.saved(CAMERA, &p));
            assert!(library.pending().unwrap().is_empty());
            assert!(library.publish_local(CAMERA, &p).await.is_err());
            assert_eq!(calls.lock().unwrap().len(), 1);
        }
    });
}

#[test]
fn publish_local_uses_existing_disk_receipt_and_rejects_missing_original() {
    block_on(async {
        let root = tempfile::tempdir().unwrap();
        let p = photo();
        let mut disk = Disk::open(root.path()).unwrap();
        disk.resume(CAMERA, &p).await.unwrap();
        disk.write(0, BYTES).await.unwrap();
        disk.complete(CAMERA, &p).await.unwrap();
        let (publisher, calls) = Script::new([Reply::Saved]);
        let mut library = Library::new(&mut disk, publisher);
        let mut missing = p.clone();
        missing.filename = "MISSING.JPG".into();
        assert!(library.publish_local(CAMERA, &missing).await.is_err());
        assert!(calls.lock().unwrap().is_empty());
        assert!(!library.saved(CAMERA, &p));
        library.publish_local(CAMERA, &p).await.unwrap();
        assert!(library.saved(CAMERA, &p));
        assert_eq!(calls.lock().unwrap().len(), 1);
    });
}
