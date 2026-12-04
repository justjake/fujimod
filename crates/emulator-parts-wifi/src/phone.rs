//! A virtual phone that joins the access point the host serves.
//!
//! When a hosted network starts beaconing, the phone authenticates (open
//! system) and associates with it, the way a phone joins a camera's network
//! for its companion app. Its frames arrive as received management frames;
//! the host's answers, transmitted as management frames addressed to the
//! phone, advance it. It consumes only what the host transmits and the board
//! time, never host state.
use serde::{Deserialize, Serialize};

const AUTHENTICATION: u16 = 0x00b0;
const ASSOCIATION_REQUEST: u16 = 0x0000;
const ASSOCIATION_RESPONSE: u16 = 0x0010;
const DISASSOCIATION: u16 = 0x00a0;
const DEAUTHENTICATION: u16 = 0x00c0;
/// ESS, short preamble and short slot time.
const CAPABILITY: u16 = 0x0421;
const LISTEN_INTERVAL: u16 = 10;
/// 802.11b basic rates and the 802.11g rates, in 500 kb/s units.
const SUPPORTED_RATES: [u8; 8] = [0x82, 0x84, 0x8b, 0x96, 0x0c, 0x12, 0x18, 0x24];
const EXTENDED_RATES: [u8; 4] = [0x30, 0x48, 0x60, 0x6c];

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PhoneOptions {
    /// The phone's station address.
    pub address: [u8; 6],
}

impl PhoneOptions {
    pub fn validate(&self, host: [u8; 6]) -> Result<(), String> {
        if self.address == [0; 6] || self.address[0] & 1 != 0 || self.address == host {
            return Err(
                "MT5931 phone address must be a nonzero unicast address other than the host's"
                    .into(),
            );
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Phase {
    /// No hosted network beacons yet.
    #[default]
    Idle,
    /// A hosted network beacons; the phone joins at `due` (board ticks), or
    /// at its first poll when `due` is not yet set.
    Waiting {
        due: Option<u64>,
    },
    Authenticating,
    Associating,
    Associated {
        aid: u16,
    },
    /// The host refused or ended the link: the frame subtype and its status
    /// or reason code.
    Refused {
        subtype: u16,
        code: u16,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Phone {
    options: PhoneOptions,
    phase: Phase,
    bssid: Option<[u8; 6]>,
    ssid: Vec<u8>,
    sequence: u16,
}

impl Phone {
    pub fn new(options: PhoneOptions) -> Self {
        Self {
            options,
            phase: Phase::Idle,
            bssid: None,
            ssid: Vec::new(),
            sequence: 0,
        }
    }

    pub fn phase(&self) -> &Phase {
        &self.phase
    }

    pub fn fingerprint(&self) -> serde_json::Value {
        serde_json::json!({
            "address": self.options.address,
            "phase": self.phase,
            "bssid": self.bssid,
            "ssid": String::from_utf8_lossy(&self.ssid),
        })
    }

    /// A hosted network started beaconing: join it unless already joining.
    pub fn network_hosted(&mut self, bssid: [u8; 6], ssid: &[u8]) {
        if matches!(self.phase, Phase::Idle | Phase::Refused { .. }) {
            self.bssid = Some(bssid);
            self.ssid = ssid.to_vec();
            self.phase = Phase::Waiting { due: None };
        }
    }

    /// The hosted network stopped.
    pub fn network_ended(&mut self, bssid: [u8; 6]) {
        if self.bssid == Some(bssid) {
            self.phase = Phase::Idle;
        }
    }

    /// The board time the phone next acts at, if it waits for one.
    pub fn deadline(&self, now: u64) -> Option<u64> {
        match self.phase {
            Phase::Waiting { due } => Some(due.unwrap_or(now).max(now)),
            _ => None,
        }
    }

    /// Advance to `now`: the authentication request once the join is due.
    pub fn poll(&mut self, now: u64, join_delay: u64) -> Option<Vec<u8>> {
        let Phase::Waiting { due } = self.phase else {
            return None;
        };
        match due {
            None => {
                self.phase = Phase::Waiting {
                    due: Some(now.saturating_add(join_delay)),
                };
                None
            }
            Some(due) if now >= due => {
                self.phase = Phase::Authenticating;
                let mut body = Vec::with_capacity(6);
                body.extend_from_slice(&0u16.to_le_bytes());
                body.extend_from_slice(&1u16.to_le_bytes());
                body.extend_from_slice(&0u16.to_le_bytes());
                Some(self.frame(AUTHENTICATION, &body))
            }
            Some(_) => None,
        }
    }

    /// A management frame the host transmitted. Returns `None` when it is
    /// not addressed to the phone, else the phone's answer frames.
    pub fn management(&mut self, frame: &[u8]) -> Option<Vec<Vec<u8>>> {
        let bssid = self.bssid?;
        if frame.len() < 24 || frame[4..10] != self.options.address || frame[10..16] != bssid {
            return None;
        }
        let subtype = u16::from_le_bytes([frame[0], frame[1]]) & 0xfc;
        let word = |at: usize| {
            frame
                .get(at..at + 2)
                .map(|bytes| u16::from_le_bytes([bytes[0], bytes[1]]))
        };
        let mut replies = Vec::new();
        match (subtype, &self.phase) {
            (AUTHENTICATION, Phase::Authenticating) if word(26) == Some(2) => {
                let status = word(28).unwrap_or(u16::MAX);
                if status == 0 {
                    self.phase = Phase::Associating;
                    replies.push(self.association_request());
                } else {
                    self.phase = Phase::Refused {
                        subtype,
                        code: status,
                    };
                }
            }
            (ASSOCIATION_RESPONSE, Phase::Associating) => {
                let status = word(26).unwrap_or(u16::MAX);
                self.phase = if status == 0 {
                    Phase::Associated {
                        aid: word(28).unwrap_or(0) & 0x3fff,
                    }
                } else {
                    Phase::Refused {
                        subtype,
                        code: status,
                    }
                };
            }
            (DEAUTHENTICATION | DISASSOCIATION, _) => {
                self.phase = Phase::Refused {
                    subtype,
                    code: word(24).unwrap_or(0),
                };
            }
            _ => {}
        }
        Some(replies)
    }

    fn association_request(&mut self) -> Vec<u8> {
        let mut body = Vec::new();
        body.extend_from_slice(&CAPABILITY.to_le_bytes());
        body.extend_from_slice(&LISTEN_INTERVAL.to_le_bytes());
        body.extend_from_slice(&[0, self.ssid.len() as u8]);
        body.extend_from_slice(&self.ssid);
        body.extend_from_slice(&[1, SUPPORTED_RATES.len() as u8]);
        body.extend_from_slice(&SUPPORTED_RATES);
        body.extend_from_slice(&[50, EXTENDED_RATES.len() as u8]);
        body.extend_from_slice(&EXTENDED_RATES);
        self.frame(ASSOCIATION_REQUEST, &body)
    }

    /// A management frame from the phone to the BSS.
    fn frame(&mut self, subtype: u16, body: &[u8]) -> Vec<u8> {
        let bssid = self.bssid.unwrap_or([0xff; 6]);
        let mut frame = vec![0u8; 24];
        frame[..2].copy_from_slice(&subtype.to_le_bytes());
        frame[4..10].copy_from_slice(&bssid);
        frame[10..16].copy_from_slice(&self.options.address);
        frame[16..22].copy_from_slice(&bssid);
        frame[22..24].copy_from_slice(&(self.sequence << 4).to_le_bytes());
        self.sequence = (self.sequence + 1) & 0xfff;
        frame.extend_from_slice(body);
        frame
    }
}
