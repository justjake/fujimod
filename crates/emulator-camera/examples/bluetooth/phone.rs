//! A single SDK discovery session. Only packets and virtual timestamps cross
//! threads. The board and the guest execution budget stay on the owner thread.
use fujimod_fuji_bluetooth::{
    Error, FujiBle, GattClient,
    att::{Bearer, Client},
};
use std::{
    sync::mpsc::{self, Receiver, SyncSender},
    thread,
    time::Duration,
};

enum Request {
    Send(Vec<u8>),
    Receive(Duration),
}

struct Link {
    requests: SyncSender<Request>,
    replies: Receiver<(Duration, Option<Vec<u8>>)>,
    now: Duration,
}

impl Bearer for Link {
    fn send(&mut self, frame: Vec<u8>) -> Result<(), Error> {
        self.requests
            .try_send(Request::Send(frame))
            .map_err(|e| Error::Transport(e.to_string()))
    }

    fn receive(&mut self, timeout: Duration) -> Result<Option<Vec<u8>>, Error> {
        self.requests
            .send(Request::Receive(self.now.saturating_add(timeout)))
            .map_err(|_| Error::Canceled)?;
        let (now, frame) = self.replies.recv().map_err(|_| Error::Canceled)?;
        self.now = now;
        Ok(frame)
    }

    fn now(&self) -> Duration {
        self.now
    }
}

fn discover(link: Link) -> Result<(), Error> {
    let client = Client::discover(link, 247, Duration::from_secs(2))?;
    if !futures_lite::future::block_on(client.has(FujiBle::IDENTITY))? {
        return Err(Error::Missing(FujiBle::IDENTITY));
    }
    Ok(())
}

pub enum Step {
    Send(Vec<u8>),
    Wait,
    Discovered,
}

pub struct Phone {
    requests: Receiver<Request>,
    replies: SyncSender<(Duration, Option<Vec<u8>>)>,
    deadline: Option<Duration>,
    worker: Option<thread::JoinHandle<Result<(), Error>>>,
}

impl Phone {
    pub fn new(now: Duration) -> Self {
        let (send, requests) = mpsc::sync_channel(2);
        let (replies, receive) = mpsc::sync_channel(0);
        let worker = thread::spawn(move || {
            discover(Link {
                requests: send,
                replies: receive,
                now,
            })
        });
        Self {
            requests,
            replies,
            deadline: None,
            worker: Some(worker),
        }
    }

    /// Run until an input is due, the camera needs to run, or discovery ends.
    /// Dropping the channels on any board failure also cancels a blocked receive.
    pub fn step(
        &mut self,
        now: Duration,
        mut take: impl FnMut() -> Result<Option<Vec<u8>>, String>,
    ) -> Result<Step, String> {
        loop {
            if let Some(end) = self.deadline {
                let frame = if now > end { None } else { take()? };
                if frame.is_none() && now < end {
                    return Ok(Step::Wait);
                }
                if let Some([_, _, lo, hi, ..]) = frame.as_deref()
                    && [*lo, *hi] != [4, 0]
                {
                    return Err(format!(
                        "unhandled L2CAP channel {:#06x}",
                        u16::from_le_bytes([*lo, *hi])
                    ));
                }
                self.replies.send((now, frame)).map_err(|e| e.to_string())?;
                self.deadline = None;
            }
            match self.requests.recv() {
                Ok(Request::Send(bytes)) => return Ok(Step::Send(bytes)),
                Ok(Request::Receive(deadline)) => self.deadline = Some(deadline),
                Err(_) => {
                    self.worker
                        .take()
                        .ok_or("phone already finished")?
                        .join()
                        .map_err(|_| "SDK worker panicked")?
                        .map_err(|e| e.to_string())?;
                    return Ok(Step::Discovered);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(mut pdu: Vec<u8>) -> Vec<u8> {
        let mut bytes = vec![pdu.len() as u8, 0, 4, 0];
        bytes.append(&mut pdu);
        bytes
    }

    #[test]
    fn discovers_identity_only_after_reading_all_declarations() {
        let mut phone = Phone::new(Duration::ZERO);
        let mut row = vec![9, 21, 1, 0, 2, 2, 0];
        row.extend(FujiBle::IDENTITY.as_u128().to_le_bytes());
        let mut reply = None;
        for (request, response) in [
            (vec![2, 247, 0], vec![3, 23, 0]),
            (vec![8, 1, 0, 255, 255, 3, 40], row),
            (vec![8, 2, 0, 255, 255, 3, 40], vec![1, 8, 2, 0, 10]),
        ] {
            let step = phone.step(Duration::ZERO, || Ok(reply.take())).unwrap();
            assert!(matches!(step, Step::Send(bytes) if bytes == frame(request)));
            assert!(matches!(
                phone.step(Duration::ZERO, || Ok(None)).unwrap(),
                Step::Wait
            ));
            reply = Some(frame(response));
        }
        assert!(matches!(
            phone.step(Duration::ZERO, || Ok(reply.take())).unwrap(),
            Step::Discovered
        ));
    }

    #[test]
    fn virtual_deadline_rejects_a_late_reply() {
        let mut phone = Phone::new(Duration::from_secs(4));
        assert!(matches!(
            phone.step(Duration::from_secs(4), || Ok(None)).unwrap(),
            Step::Send(_)
        ));
        assert!(
            matches!(phone.step(Duration::from_secs(7), || panic!("late frame")).err(), Some(e) if e.contains("timeout"))
        );
    }
}
