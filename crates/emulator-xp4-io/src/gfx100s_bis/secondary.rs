//! The initialized companion-to-companion link, bounded to the observed four-byte operations.
use super::{ACK, BUSY, checked_word, operating::Request};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::VecDeque;

// Counts in both matched reload registers of the original inner master timer.
// In the paired comparison the timer clock and the camera tick use the same scale.
const COMMAND_TICKS: u64 = 12500;
const PHASE_TICKS: u64 = 7500;
const SEPARATOR: u32 = 0x3fc0;
const QUERY: u32 = 0x008b4680;
// Five preceding words and the waiting read are the largest authenticated outstanding batch.
const MAX_WORDS: usize = 6;

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
struct Job {
    fields: u32,
    request: Option<u64>,
}
impl Job {
    fn kind(self) -> u32 {
        self.fields & 0xffc0
    }
    fn valid(self) -> bool {
        match self.fields {
            QUERY => self.request.is_some(),
            0x00012000 | 0x00022000 | 0x00022a00 | 0x80002c40 | 0x00202a40 | 0x00242a40
            | SEPARATOR => self.request.is_none(),
            _ => false,
        }
    }
    fn reply(self) -> u32 {
        // Selector 0x0B is unit 1, channel 3. The reset-disabled ADC worker writes zero,
        // returns -11, and its original caller converts this to a successful halfword.
        checked_word(if self.fields == QUERY {
            self.kind()
        } else {
            self.fields
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum Stage {
    Poll,
    Data,
    FinalAck(u16),
}

#[derive(Clone, Copy, Serialize, Deserialize)]
struct Active {
    job: Job,
    previous: Option<u32>,
    stage: Stage,
    due: u64,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Link {
    started: bool,
    queued: VecDeque<Job>,
    active: Option<Active>,
    sequence: u8,
    words: u64,
    last: Option<(u64, u32, u32)>,
    reads: u64,
    refused: bool,
}

impl Link {
    pub(super) fn pending_reads(&self) -> impl Iterator<Item = u64> + '_ {
        self.active
            .iter()
            .map(|a| &a.job)
            .chain(self.queued.iter())
            .filter_map(|j| j.request)
    }
    pub(super) fn valid(&self) -> bool {
        self.sequence < 8
            && self.last.is_some() == (self.words != 0)
            && self.reads <= self.words / 4
            && (self.started || (self.words == 0 && self.active.is_none()))
            && self.pending_reads().count() <= 1
            && self.queued.len() + usize::from(self.active.is_some()) <= MAX_WORDS
            && self.queued.iter().all(|j| j.valid())
            && self.active.is_none_or(|a| {
                self.started
                    && a.job.valid()
                    && a.previous.is_none_or(|kind| {
                        matches!(kind, 0x2000 | 0x2a00 | 0x2c40 | 0x2a40 | SEPARATOR)
                    })
            })
    }

    pub(super) fn summary(&self) -> Value {
        json!({"kind":"paired-reset-disabled-adc","started":self.started,"queued":self.queued.len(),
            "words":self.words,"last":self.last,"reads":self.reads,"refused":self.refused})
    }

    pub(super) fn deadline(&self) -> Option<u64> {
        self.active.map(|a| a.due)
    }

    pub(super) fn acknowledge(&mut self, request: Request, tick: u64) -> Result<(), String> {
        let Request::Set(fields) = request else {
            return Ok(());
        };
        let separator = match fields {
            0x00012000 | 0x00022000 | 0x00022a00 | 0x00202a40 | 0x00242a40 => true,
            0x80002c40 => false,
            _ => return Ok(()),
        };
        self.reserve(1 + usize::from(separator), tick)?;
        self.queued.push_back(Job {
            fields,
            request: None,
        });
        if separator {
            self.queued.push_back(Job {
                fields: SEPARATOR,
                request: None,
            });
        }
        self.start_queued(tick);
        Ok(())
    }

    pub(super) fn request_read(&mut self, tick: u64) -> Result<(), String> {
        self.reserve(1, tick)?;
        self.queued.push_back(Job {
            fields: QUERY,
            request: Some(tick),
        });
        // The retained paired scheduler connects the armed inner descriptor when the primary
        // first waits on its result. Subsequent accepted writes run on the established link.
        self.started = true;
        self.start_queued(tick);
        Ok(())
    }

    fn reserve(&self, count: usize, tick: u64) -> Result<(), String> {
        if self.queued.len() + usize::from(self.active.is_some()) + count > MAX_WORDS {
            return Err("GFX100S secondary queue exceeds the qualified batch".into());
        }
        if tick
            .checked_add((MAX_WORDS as u64 + 1) * (COMMAND_TICKS + 2 * PHASE_TICKS))
            .is_none()
        {
            return Err("GFX100S secondary timer overflow".into());
        }
        Ok(())
    }

    fn shifted(&mut self, tick: u64, tx: u32, rx: u32) {
        self.words += 1;
        self.last = Some((tick, tx, rx));
    }

    fn command(&mut self, job: Job, previous: Option<u32>, rx: u32, tick: u64) {
        self.shifted(tick, checked_word(job.fields), rx);
        self.active = Some(Active {
            job,
            previous,
            stage: Stage::Poll,
            due: tick + COMMAND_TICKS,
        });
    }

    fn start_queued(&mut self, tick: u64) {
        if self.started && !self.refused && self.active.is_none() {
            if let Some(job) = self.queued.pop_front() {
                self.command(job, None, 0, tick);
            }
        }
    }

    fn checked_input(bytes: &[u8]) -> Result<u32, ()> {
        let word = u32::from_be_bytes(bytes.try_into().map_err(|_| ())?);
        if checked_word(word) != word {
            return Err(());
        }
        Ok(word)
    }

    fn receive_data(&mut self, tick: u64, bytes: &[u8]) -> Result<(), ()> {
        let active = self.active.ok_or(())?;
        let rx = Self::checked_input(bytes)?;
        if active.stage != Stage::Data || active.due != tick || rx & 0xffc0 != active.job.kind() {
            return Err(());
        }
        if active.job.request.is_none()
            && let Some(next) = self.queued.pop_front()
        {
            self.sequence = (self.sequence + 1) & 7;
            self.command(next, Some(active.job.kind()), rx, tick);
        } else {
            self.shifted(tick, 0, rx);
            self.active = Some(Active {
                stage: Stage::FinalAck((rx >> 16) as u16),
                due: tick + PHASE_TICKS,
                ..active
            });
        }
        Ok(())
    }

    fn receive_final_ack(
        &mut self,
        tick: u64,
        bytes: &[u8],
    ) -> Result<Option<(u64, u64, u16)>, ()> {
        let active = self.active.ok_or(())?;
        let Stage::FinalAck(data) = active.stage else {
            return Err(());
        };
        let rx = Self::checked_input(bytes)?;
        if active.due != tick || rx != checked_word(ACK | (u32::from(self.sequence) << 24)) {
            return Err(());
        }
        self.shifted(tick, checked_word(ACK | active.job.kind()), rx);
        self.sequence = (self.sequence + 1) & 7;
        self.active = None;
        self.start_queued(tick);
        Ok(active.job.request.map(|id| {
            self.reads += 1;
            (id, tick, data)
        }))
    }

    /// One due inner master transfer. A read result is released only after its matching final ACK.
    pub(super) fn transfer(&mut self) -> Option<(u64, u64, u16)> {
        let active = self.active?;
        let tick = active.due;
        let sequence = u32::from(self.sequence) << 24;
        match active.stage {
            Stage::Poll => {
                let tx = checked_word(ACK | sequence | active.previous.unwrap_or(BUSY));
                let prior_sequence = if active.previous.is_some() {
                    u32::from(self.sequence.wrapping_sub(1) & 7) << 24
                } else {
                    0
                };
                // On this initialized peer the queued slave worker completes before its 7500-count
                // compare, so the first poll clocks a checked READY for the active command.
                let rx = checked_word(ACK | prior_sequence | active.job.kind());
                self.shifted(tick, tx, rx);
                self.active = Some(Active {
                    stage: Stage::Data,
                    due: tick + PHASE_TICKS,
                    ..active
                });
            }
            Stage::Data => {
                if self
                    .receive_data(tick, &active.job.reply().to_be_bytes())
                    .is_err()
                {
                    self.active = None;
                    self.refused = true;
                }
            }
            Stage::FinalAck(_) => {
                match self.receive_final_ack(tick, &checked_word(ACK | sequence).to_be_bytes()) {
                    Ok(result) => return result,
                    Err(()) => {
                        self.active = None;
                        self.refused = true;
                    }
                }
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn halfword_and_final_ack_are_both_required() {
        let mut link = Link::default();
        link.request_read(100).unwrap();
        assert!(link.transfer().is_none());
        let data_tick = 20100;
        let good = checked_word(0x5a3c4680).to_be_bytes();
        assert!(
            link.receive_final_ack(data_tick, &checked_word(ACK).to_be_bytes())
                .is_err()
        );
        for wrong in [
            good[..3].to_vec(),
            vec![0; 5],
            checked_word(0x5a3c4600).to_be_bytes().to_vec(),
            (u32::from_be_bytes(good) ^ 2).to_be_bytes().to_vec(),
        ] {
            assert!(link.receive_data(data_tick, &wrong).is_err());
            assert_eq!(link.deadline(), Some(data_tick));
            assert_eq!(link.reads, 0);
        }
        link.receive_data(data_tick, &good).unwrap();
        let at = data_tick + PHASE_TICKS;
        for wrong in [
            checked_word(ACK | 1 << 24),
            checked_word(ACK | 0x4680),
            checked_word(ACK) ^ 2,
        ] {
            assert!(link.receive_final_ack(at, &wrong.to_be_bytes()).is_err());
            assert_eq!(link.reads, 0);
        }
        assert_eq!(
            link.receive_final_ack(at, &checked_word(ACK).to_be_bytes())
                .unwrap(),
            Some((100, at, 0x5a3c))
        );
        assert!(
            link.receive_final_ack(at, &checked_word(ACK).to_be_bytes())
                .is_err()
        );
    }
}
