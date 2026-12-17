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
    changed: bool,
}

impl Registrations {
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
            let (_, reply) = state.pending.take().unwrap();
            let _ = reply.send(allow);
        }
    }

    pub fn remember(&self, name: String) {
        let mut state = self.0.lock().unwrap();
        if !state.known.contains(&name) {
            state.known.push(name);
            state.changed = true;
        }
    }

    pub fn restore(&self, names: Vec<String>) {
        let mut state = self.0.lock().unwrap();
        state.known = names;
        state.changed = false;
    }

    pub fn known(&self) -> Vec<String> {
        self.0.lock().unwrap().known.clone()
    }

    pub fn take_completed(&self) -> Option<Vec<String>> {
        let mut state = self.0.lock().unwrap();
        std::mem::take(&mut state.changed).then(|| state.known.clone())
    }

    fn begin(&self, camera: String, address: String) -> (u64, mpsc::Receiver<bool>) {
        let (tx, rx) = mpsc::channel();
        let mut state = self.0.lock().unwrap();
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
