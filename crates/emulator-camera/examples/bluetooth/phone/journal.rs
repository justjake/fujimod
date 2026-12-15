//! Rebuild the SDK worker at an outstanding ATT receive. Only the worker
//! sees the prefix again. The restored controller must never receive it.
use super::{Goal, Phone, Request};
use serde::{Deserialize, Serialize};
use std::time::Duration;

#[derive(Serialize, Deserialize)]
enum Exchange {
    Send(Vec<u8>),
    Receive {
        deadline: Duration,
        at: Duration,
        frame: Option<Vec<u8>>,
    },
    Secure {
        deadline: Duration,
        at: Duration,
    },
    BeforeShutter,
    BeforeImport,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Journal {
    start: Duration,
    prefix: Vec<Exchange>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pending {
    journal: Journal,
    deadline: Duration,
}

impl Journal {
    pub(super) fn new(start: Duration) -> Self {
        Self {
            start,
            prefix: Vec::new(),
        }
    }
}

impl Phone {
    pub fn record(&mut self, start: Duration) {
        self.journal = Some(Journal::new(start));
    }

    pub(super) fn sent(&mut self, bytes: &[u8]) {
        if let Some(j) = &mut self.journal {
            j.prefix.push(Exchange::Send(bytes.to_vec()));
        }
    }

    pub(super) fn received(&mut self, deadline: Duration, at: Duration, frame: &Option<Vec<u8>>) {
        if let Some(j) = &mut self.journal {
            j.prefix.push(Exchange::Receive {
                deadline,
                at,
                frame: frame.clone(),
            });
        }
    }

    pub(super) fn secured(&mut self, deadline: Duration, at: Duration) {
        if let Some(j) = &mut self.journal {
            j.prefix.push(Exchange::Secure { deadline, at });
        }
    }

    pub(super) fn capture_boundary(&mut self, import: bool) {
        if let Some(j) = &mut self.journal {
            j.prefix.push(if import {
                Exchange::BeforeImport
            } else {
                Exchange::BeforeShutter
            });
        }
    }

    /// Only one checkpoint per recording. Never serialize SMP, a link key,
    /// thread handles or a bearer channel.
    pub fn take_pending(&mut self) -> Option<Pending> {
        if self.security.is_some() || self.resuming.is_some() || self.resume_key.is_some() {
            return None;
        }
        let deadline = self.deadline?;
        Some(Pending {
            journal: self.journal.take()?,
            deadline,
        })
    }
}

impl Pending {
    pub fn restore(self, now: Duration, goal: Goal, record: bool) -> Result<Phone, String> {
        let mut phone = Phone::new(self.journal.start, goal, None);
        self.rebuild(&mut phone, now, goal, record)?;
        Ok(phone)
    }

    fn rebuild(
        self,
        phone: &mut Phone,
        now: Duration,
        goal: Goal,
        record: bool,
    ) -> Result<(), String> {
        let mut clock = self.journal.start;
        let mut secure = false;
        let mut shutter = false;
        let mut captured = false;
        if clock > now || self.deadline <= now {
            return Err("invalid pending phone clock".into());
        }
        let next = || {
            phone
                .requests
                .recv()
                .map_err(|_| "SDK ended before checkpoint")
        };
        for (index, exchange) in self.journal.prefix.iter().enumerate() {
            match (next()?, exchange) {
                (Request::Send(actual), Exchange::Send(expected)) if actual == *expected => {}
                (
                    Request::Receive(end),
                    Exchange::Receive {
                        deadline,
                        at,
                        frame,
                    },
                ) if end == *deadline
                    && *at >= clock
                    && *at <= now
                    && if frame.is_some() {
                        *at <= end
                    } else {
                        *at >= end
                    } =>
                {
                    phone
                        .replies
                        .send((*at, frame.clone()))
                        .map_err(|_| "SDK receive canceled during restore")?;
                    clock = *at;
                }
                (Request::Secure(end, done), Exchange::Secure { deadline, at })
                    if !secure && end == *deadline && *at >= clock && *at <= end && *at <= now =>
                {
                    done.send(*at)
                        .map_err(|_| "SDK security canceled during restore")?;
                    clock = *at;
                    secure = true;
                }
                (Request::BeforeShutter, Exchange::BeforeShutter) if !shutter => shutter = true,
                (Request::BeforeImport, Exchange::BeforeImport) if shutter && !captured => {
                    captured = true
                }
                _ => return Err(format!("SDK diverged at phone exchange {index}")),
            }
        }
        if !secure
            || shutter != captured
            || captured != (goal == Goal::WifiAfterCapture)
            || !matches!(next()?, Request::Receive(deadline) if deadline == self.deadline)
        {
            return Err("SDK checkpoint is not at the expected secure receive".into());
        }
        phone.deadline = Some(self.deadline);
        phone.journal = record.then_some(self.journal);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::Step;
    use super::*;
    use fujimod_emulator_devices::checkpoint::Checkpoint;
    use fujimod_fuji_bluetooth::FujiBle;

    fn frame(body: &[u8]) -> Vec<u8> {
        let mut packet = (body.len() as u16).to_le_bytes().to_vec();
        packet.extend([4, 0]);
        packet.extend(body);
        packet
    }

    // SDK registration is suspended awaiting SECURE_STATUS. The peer has
    // already received that read and every previous discovery request.
    fn pending() -> Pending {
        let mut row = vec![9, 21, 1, 0, 8, 2, 0];
        row.extend(FujiBle::IDENTITY.as_u128().to_le_bytes());
        row.extend([3, 0, 10, 4, 0]);
        row.extend(FujiBle::SECURE_STATUS.as_u128().to_le_bytes());
        let mut journal = Journal::new(Duration::ZERO);
        let deadline = Duration::from_secs(2);
        for (send, receive) in [
            (vec![2, 247, 0], vec![3, 247, 0]),
            (vec![8, 1, 0, 255, 255, 3, 40], row),
            (vec![8, 4, 0, 255, 255, 3, 40], vec![1, 8, 4, 0, 10]),
        ] {
            journal.prefix.push(Exchange::Send(frame(&send)));
            journal.prefix.push(Exchange::Receive {
                deadline,
                at: Duration::ZERO,
                frame: Some(frame(&receive)),
            });
        }
        journal.prefix.push(Exchange::Secure {
            deadline,
            at: Duration::from_millis(100),
        });
        journal.prefix.push(Exchange::Send(frame(&[10, 4, 0])));
        Pending {
            journal,
            deadline: Duration::from_millis(2100),
        }
    }

    #[test]
    fn resumed_worker_consumes_live_reply_once_without_resending_registration() {
        let saved = Checkpoint::encode("pending", &pending()).unwrap();
        let pending: Pending = saved.decode("pending").unwrap();
        let now = Duration::from_millis(150);
        let mut phone = pending.restore(now, Goal::Wifi, true).unwrap();
        assert!(matches!(
            phone.step(now, true, || Ok(None)).unwrap(),
            Step::Wait
        ));
        let mut phone = phone
            .take_pending()
            .unwrap()
            .restore(now, Goal::Wifi, false)
            .unwrap();
        let mut reply = Some(frame(&[11, 1, 2, 3, 4]));
        assert!(
            matches!(phone.step(now,true,||Ok(reply.take())).unwrap(),Step::Send(bytes) if bytes==frame(&[18,4,0,1,2,3,0x20]))
        );
        assert!(reply.is_none());
    }

    #[test]
    fn stale_inconsistent_and_diverged_prefixes_fail_closed() {
        let now = Duration::from_millis(150);
        assert!(
            pending()
                .restore(Duration::from_secs(3), Goal::Wifi, false)
                .is_err()
        );
        assert!(
            pending()
                .restore(now, Goal::WifiAfterCapture, false)
                .is_err()
        );
        let mut changed = pending();
        changed.journal.prefix[0] = Exchange::Send(frame(&[2, 23, 0]));
        assert!(changed.restore(now, Goal::Wifi, false).is_err());
        let mut changed = pending();
        changed.deadline += Duration::from_millis(1);
        assert!(changed.restore(now, Goal::Wifi, false).is_err());
        let mut changed = pending();
        changed.journal.prefix.remove(6);
        assert!(changed.restore(now, Goal::Wifi, false).is_err());
    }
}
