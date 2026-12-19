//! Only newly published Photos assets in the current queue drain qualify.
//! Tickets never go to disk and cannot be reconstructed from import history.
use std::sync::{
    Mutex,
    mpsc::{self, Receiver, SyncSender},
};

#[derive(Clone, serde::Serialize, facet::Facet)]
pub struct CleanupPrompt {
    id: String,
    pub assets: Vec<String>,
    pub camera: String,
}

struct Pending {
    prompt: CleanupPrompt,
    answer: SyncSender<bool>,
}

#[derive(Default)]
struct State {
    run: String,
    files: Vec<(String, [u8; 48])>,
    pending: Option<Pending>,
    result: Option<String>,
}

#[derive(Default)]
pub(crate) struct Cleanup(Mutex<State>);

impl Cleanup {
    pub fn record(&self, run: &str, asset: &str, token: [u8; 16], digest: [u8; 32]) -> bool {
        let mut s = self.0.lock().unwrap();
        if s.run != run {
            s.run = run.to_owned();
            s.files.clear();
        }
        if asset.is_empty() || s.files.iter().any(|(a, b)| a == asset || b[..16] == token) {
            return false;
        }
        let mut request = [0; 48];
        request[..16].copy_from_slice(&token);
        request[16..].copy_from_slice(&digest);
        if s.files.len() == 64 {
            s.files.remove(0);
        }
        s.files.push((asset.to_owned(), request));
        true
    }

    pub fn prompt(&self) -> Option<CleanupPrompt> {
        self.0
            .lock()
            .unwrap()
            .pending
            .as_ref()
            .map(|p| p.prompt.clone())
    }

    pub fn result(&self) -> Option<String> {
        self.0.lock().unwrap().result.clone()
    }

    pub fn open(&self, run: &str, camera: String) -> Option<(Receiver<bool>, Vec<[u8; 48]>)> {
        let mut s = self.0.lock().unwrap();
        if s.run != run || s.files.is_empty() || s.pending.is_some() {
            return None;
        }
        let (answer, rx) = mpsc::sync_channel(1);
        let (assets, requests) = s.files.drain(..).unzip();
        s.pending = Some(Pending {
            prompt: CleanupPrompt {
                id: run.to_owned(),
                assets,
                camera,
            },
            answer,
        });
        Some((rx, requests))
    }

    pub fn respond(&self, run: &str, erase: bool) {
        let mut s = self.0.lock().unwrap();
        if s.pending.as_ref().is_some_and(|p| p.prompt.id == run) {
            let _ = s.pending.take().unwrap().answer.try_send(erase);
        }
    }

    pub fn report(&self, result: Option<String>) {
        self.0.lock().unwrap().result = result;
    }
}

#[test]
fn confirmation_is_single_use_and_scoped_to_one_run() {
    let c = Cleanup::default();
    assert!(!c.record("1", "", [1; 16], [1; 32]));
    assert!(c.record("1", "first", [1; 16], [1; 32]));
    assert!(c.record("2", "second", [2; 16], [3; 32]));
    assert!(!c.record("2", "second", [4; 16], [5; 32]));
    assert!(c.open("1", "X70".into()).is_none());
    let (rx, requests) = c.open("2", "X70".into()).unwrap();
    assert_eq!(c.prompt().unwrap().assets, ["second"]);
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0][16..], [3; 32]);
    c.respond("1", true);
    assert!(rx.try_recv().is_err());
    c.respond("2", false);
    c.respond("2", true);
    assert!(!rx.try_recv().unwrap());
    assert!(c.open("2", "X70".into()).is_none());
}
