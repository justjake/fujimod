//! A decision belongs to one open REGISTER callback. The shell can refresh
//! asynchronously, so keep completed registrations until Crux consumes them.
use crate::Shell;
use std::{
    sync::{Mutex, mpsc},
    time::{Duration, Instant},
};

#[derive(Clone, serde::Serialize, facet::Facet)]
pub struct Registration {
    pub id: u64,
    pub camera: String,
    pub address: String,
}

#[derive(Default)]
pub(crate) struct Registrations(Mutex<State>);

#[derive(Default)]
struct State {
    sequence: u64,
    pending: Option<(Registration, mpsc::Sender<bool>)>,
    known: Vec<String>,
    selected: Option<(String, Option<String>)>,
    approved: Option<(String, String)>,
    completed: Vec<(String, String)>,
}

impl Registrations {
    pub fn select(&self, id: &str, playback: Option<String>) {
        self.0.lock().unwrap().selected = Some((id.to_owned(), playback));
    }

    pub fn accepts(&self, name: &str, selected_only: bool) -> bool {
        let state = self.0.lock().unwrap();
        state.known.iter().any(|n| n == name)
            && (!selected_only
                || state
                    .selected
                    .as_ref()
                    .is_none_or(|(_, assigned)| assigned.as_deref() == Some(name)))
    }

    pub fn prompt(&self) -> Option<Registration> {
        self.0
            .lock()
            .unwrap()
            .pending
            .as_ref()
            .map(|(r, _)| r.clone())
    }

    pub fn decide(&self, id: u64, allow: bool) {
        let mut state = self.0.lock().unwrap();
        if let Some((request, _)) = &state.pending
            && request.id == id
        {
            let (request, reply) = state.pending.take().unwrap();
            state.approved = state
                .selected
                .as_ref()
                .filter(|_| allow)
                .map(|(owner, _)| (owner.clone(), request.camera));
            let _ = reply.send(allow);
        }
    }

    pub fn remember(&self, name: String) {
        let mut state = self.0.lock().unwrap();
        // Only the successful REGISTER reply calls remember. The user may
        // have selected another profile since approving this exact callback.
        let owner = state
            .approved
            .take()
            .filter(|(_, n)| n == &name)
            .map(|(id, _)| id);
        if !state.known.contains(&name) {
            state.known.push(name.clone());
        } else if owner.is_none() {
            return;
        }
        if let Some(id) = owner.or_else(|| state.selected.as_ref().map(|(id, _)| id.clone())) {
            state.completed.push((id, name));
        }
    }

    pub fn restore(&self, names: Vec<String>) {
        self.0.lock().unwrap().known = names;
    }

    pub fn has_cameras(&self) -> bool {
        !self.0.lock().unwrap().known.is_empty()
    }

    pub fn known(&self) -> Vec<String> {
        self.0.lock().unwrap().known.clone()
    }

    pub fn take_completed(&self) -> Vec<(String, String)> {
        std::mem::take(&mut self.0.lock().unwrap().completed)
    }

    fn begin(&self, camera: String, address: String) -> (u64, mpsc::Receiver<bool>) {
        let (tx, rx) = mpsc::channel();
        let mut state = self.0.lock().unwrap();
        state.approved = None;
        state.sequence += 1;
        let id = state.sequence;
        state.pending = Some((
            Registration {
                id,
                camera,
                address,
            },
            tx,
        ));
        (id, rx)
    }

    pub fn confirm(&self, shell: &Shell, camera: &str, ip: std::net::IpAddr) -> bool {
        let (id, reply) = self.begin(camera.into(), ip.to_string());
        shell.refresh();
        let start = Instant::now();
        while !shell.stopped() && start.elapsed() < Duration::from_secs(30) {
            match reply.recv_timeout(Duration::from_millis(100)) {
                Ok(allow) => return allow && !shell.stopped(),
                Err(mpsc::RecvTimeoutError::Timeout) => (),
                Err(_) => break,
            }
        }
        self.decide(id, false);
        shell.refresh();
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registration_is_bound_to_the_profile_that_approved_it() {
        let requests = Registrations::default();
        requests.restore(vec!["X70".into()]);
        requests.select("first", Some("X70".into()));
        assert!(requests.accepts("X70", true));
        requests.select("second", None);
        assert!(requests.accepts("X70", false));
        assert!(!requests.accepts("X70", true));
        let (attempt, reply) = requests.begin("X70".into(), "ip".into());
        requests.decide(attempt, true);
        assert!(reply.recv().unwrap());
        assert!(requests.take_completed().is_empty());
        requests.select("first", Some("X70".into()));
        requests.remember("X70".into());
        assert_eq!(requests.take_completed(), [("second".into(), "X70".into())]);
    }

    #[test]
    fn decisions_cannot_authorize_a_later_callback() {
        let requests = Registrations::default();
        let (first, _) = requests.begin("camera".into(), "ip".into());
        let (second, rx) = requests.begin("camera".into(), "ip".into());
        requests.decide(first, true);
        assert_eq!(requests.prompt().unwrap().id, second);
        requests.decide(second, false);
        requests.decide(second, true);
        assert!(!rx.recv().unwrap());
        assert!(requests.prompt().is_none());
    }
}
