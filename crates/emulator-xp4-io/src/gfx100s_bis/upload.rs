//! Bounded inbound RAM upload. The body supplies a descriptor, then numbered data frames.
use super::PAGE;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

pub const DESCRIBE: u32 = 0x18 << 6;
pub const START: u32 = 0xb0 << 6;
const PAGES: usize = 3;
const TERMINAL: u16 = 0xffff;
const END_ACK: u16 = 0xff00;

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct Spec(u16);
impl Spec {
    pub fn decode(fields: u32) -> Option<Self> {
        if fields & 0xffff != DESCRIBE {
            return None;
        }
        let raw = (fields >> 16) as u16;
        let count = raw & 0x7ff;
        let shift = (raw >> 11) & 15;
        let marked = raw >> 15;
        (usize::from(count) == PAGES && shift == 11 && marked == 1).then_some(Self(raw))
    }
    pub fn fields(self) -> u32 {
        (u32::from(self.0) << 16) | DESCRIBE
    }
    fn count(self) -> u16 {
        self.0 & 0x7ff
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Disposition {
    More,
    Complete,
    EarlyTerminal,
    BadChecksum,
    UnexpectedIndex,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Receiver {
    spec: Spec,
    input: Vec<u8>,
    ram: Vec<u8>,
    marker: u16,
    expected: u16,
    pub copies: Vec<u16>,
    pub result: Option<Disposition>,
}
impl Receiver {
    pub fn new(spec: Spec) -> Self {
        Self {
            spec,
            input: vec![0; PAGE + 3],
            ram: vec![0; PAGES * PAGE],
            marker: 1,
            expected: 0,
            copies: Vec::with_capacity(PAGES),
            result: None,
        }
    }
    pub(super) fn valid(&self) -> bool {
        Spec::decode(self.spec.fields()).is_some()
            && self.input.len() == PAGE + 3
            && self.ram.len() == PAGES * PAGE
            && matches!(self.marker, 1 | 2 | TERMINAL | END_ACK)
            && self.expected < self.spec.count()
            && self.copies.len() <= PAGES + 1
            && self.copies.iter().all(|&n| n < self.spec.count())
    }
    pub(super) fn summary(&self) -> Value {
        let page_sha256: Vec<_> = self
            .ram
            .chunks_exact(PAGE)
            .map(|page| format!("{:x}", Sha256::digest(page)))
            .collect();
        json!({"copies":self.copies,"result":self.result,"page_sha256":page_sha256})
    }
    pub fn byte(&mut self, pos: usize, tx: u8) -> u8 {
        self.input[pos] = tx;
        match pos {
            0 => self.marker.to_be_bytes()[0],
            1 => self.marker.to_be_bytes()[1],
            p if p == PAGE + 2 => 0x5a,
            _ => 0,
        }
    }
    #[cfg(test)]
    pub fn ram(&self) -> &[u8] {
        &self.ram
    }
    pub fn finish(&mut self) -> Disposition {
        let index = u16::from_be_bytes([self.input[0], self.input[1]]);
        let sum = self.input[..PAGE + 2]
            .iter()
            .fold(0u8, |s, v| s.wrapping_add(*v));
        let outcome = if sum != self.input[PAGE + 2] {
            Disposition::BadChecksum
        } else if index == TERMINAL {
            // The original RAM copy clears the flag selecting the early task-3 route.
            if self.copies.is_empty() {
                Disposition::EarlyTerminal
            } else {
                Disposition::Complete
            }
        } else if (index != 0 && index != self.expected) || index >= self.spec.count() {
            Disposition::UnexpectedIndex
        } else {
            let start = usize::from(index) * PAGE;
            self.ram[start..start + PAGE].copy_from_slice(&self.input[2..2 + PAGE]);
            self.copies.push(index);
            if self.marker == END_ACK {
                // The original makes the indexed RAM copy before rejecting its exhausted counter.
                Disposition::UnexpectedIndex
            } else {
                if self.marker == TERMINAL {
                    self.marker = END_ACK;
                } else {
                    self.expected = self.marker;
                    let next = self.marker + 1;
                    self.marker = if next == self.spec.count() {
                        TERMINAL
                    } else {
                        next
                    };
                }
                Disposition::More
            }
        };
        self.result = Some(outcome);
        outcome
    }
}
