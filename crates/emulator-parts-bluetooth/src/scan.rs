//! Legacy LE scanning. A peer supplies timed radio packets or a preselected
//! stream of PDUs already received within a scan window.
//! Bluetooth Core Vol 4 Part E §§7.8.10–11 and 7.7.65.2.
use super::{Advertisement, accept_list::AcceptList, address_valid, random_address_valid, word};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

const HISTORY: usize = 64;
const SCAN_UNIT_US: u64 = 625;
type Address = (u8, [u8; 6]);

// Core Vol 6 Part B §4.4.3.2 example backoff. The next input PDU closes
// the prior request's response window, so no wall clock enters replay.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Backoff {
    pending: Option<Address>,
    previous: Option<bool>,
    limit: u16,
    count: u16,
    state: u64,
}

impl Default for Backoff {
    fn default() -> Self {
        Self {
            pending: None,
            previous: None,
            limit: 1,
            count: 1,
            state: 0,
        }
    }
}

impl Backoff {
    fn valid(&self) -> bool {
        self.limit.is_power_of_two()
            && self.limit <= 256
            && (1..=self.limit).contains(&self.count)
            && self
                .pending
                .is_none_or(|(kind, address)| self.count == 1 && valid_address(kind, address))
    }

    fn request(&mut self, address: Address) -> bool {
        if self.count > 1 {
            self.count -= 1;
            return false;
        }
        self.pending = Some(address);
        true
    }

    fn finish(&mut self, success: bool, local: [u8; 6]) {
        self.pending = None;
        if self.previous == Some(success) {
            self.limit = if success {
                (self.limit / 2).max(1)
            } else {
                (self.limit * 2).min(256)
            };
            self.previous = None;
        } else {
            self.previous = Some(success);
        }
        // Independent deterministic PRNG for each scanner, separate from LE Rand.
        let mut seed = [0; 8];
        seed[..6].copy_from_slice(&local);
        self.state = self
            .state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add((u64::from_le_bytes(seed) << 1) | 1);
        self.count = 1 + ((self.state >> 48) as u16 & (self.limit - 1));
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Scan {
    active: bool,
    interval: u16,
    window: u16,
    random: bool,
    #[serde(default)]
    accepted_only: bool,
    pub enabled: bool,
    filter: bool,
    seen: VecDeque<Address>,
    #[serde(default)]
    responses: VecDeque<Address>,
    #[serde(default)]
    backoff: Backoff,
    #[serde(default)]
    elapsed_us: u64,
}

impl Default for Scan {
    fn default() -> Self {
        Self {
            active: false,
            interval: 16,
            window: 16,
            random: false,
            accepted_only: false,
            enabled: false,
            filter: false,
            seen: VecDeque::new(),
            responses: VecDeque::new(),
            backoff: Backoff::default(),
            elapsed_us: 0,
        }
    }
}

fn valid_address(kind: u8, address: [u8; 6]) -> bool {
    match kind {
        0 => address_valid(address),
        1 => random_address_valid(address),
        _ => false,
    }
}

impl Scan {
    pub fn valid(&self, has_random: bool, list: &AcceptList) -> bool {
        (4..=0x4000).contains(&self.interval)
            && (4..=self.interval).contains(&self.window)
            && (!self.enabled || !self.random || has_random)
            && (self.enabled || self.elapsed_us == 0)
            && (!self.filter || self.enabled)
            && (self.active || self.responses.is_empty())
            && ((self.enabled && self.active) || self.backoff == Backoff::default())
            && self.backoff.valid()
            && (!self.accepted_only
                || self
                    .backoff
                    .pending
                    .is_none_or(|(kind, address)| list.contains(kind, address)))
            && [&self.seen, &self.responses].into_iter().all(|history| {
                (self.filter || history.is_empty())
                    && history.len() <= HISTORY
                    && history.iter().enumerate().all(|(i, &key)| {
                        valid_address(key.0, key.1)
                            && !history.range(..i).any(|&prior| prior == key)
                    })
            })
    }

    fn interval_us(&self) -> u64 {
        u64::from(self.interval) * SCAN_UNIT_US
    }

    // Core Vol 6 Part B §4.4.3 permits a choice of channel order. Start
    // at 37 and visit every primary channel once per three scan intervals.
    fn channel(&self, elapsed_us: u64) -> Option<u8> {
        let period = self.interval_us();
        (self.enabled && elapsed_us % period < u64::from(self.window) * SCAN_UNIT_US)
            .then(|| 37 + (elapsed_us / period % 3) as u8)
    }

    pub fn parameters(&mut self, args: &[u8]) -> Result<u8, String> {
        if self.enabled {
            return Ok(0x0c);
        }
        let interval = word(&args[1..]);
        let window = word(&args[3..]);
        if args[0] > 1
            || !(4..=0x4000).contains(&interval)
            || !(4..=interval).contains(&window)
            || args[5] > 3
            || args[6] > 3
        {
            return Ok(0x12);
        }
        if args[5] > 1 || args[6] > 1 {
            return Err("LE scan privacy and extended filter policies are not modeled".into());
        }
        self.active = args[0] != 0;
        self.interval = interval;
        self.window = window;
        self.random = args[5] != 0;
        self.accepted_only = args[6] == 1;
        Ok(0)
    }

    pub fn uses_list(&self) -> bool {
        self.enabled && self.accepted_only
    }

    pub fn enable(&mut self, args: &[u8], has_random: bool) -> u8 {
        if args[0] > 1 || (args[0] == 1 && (args[1] > 1 || (self.random && !has_random))) {
            return 0x12;
        }
        self.enabled = args[0] == 1;
        self.filter = self.enabled && args[1] == 1;
        if !self.filter {
            self.seen.clear();
            self.responses.clear();
        }
        if !self.enabled {
            self.backoff = Backoff::default();
            self.elapsed_us = 0;
        }
        0
    }

    // Core Vol 6 Part B §4.4.3.5. An advertisement and a scan response
    // each produce reports. Data changes do not invalidate a duplicate.
    fn report(&mut self, key: Address, kind: u8, data: &[u8], rssi: i8) -> Vec<u8> {
        if self.filter {
            let history = if kind == 4 {
                &mut self.responses
            } else {
                &mut self.seen
            };
            if history.contains(&key) {
                return Vec::new();
            }
            if history.len() == HISTORY {
                history.pop_front();
            }
            history.push_back(key);
        }
        let mut event = vec![4, 0x3e, 12 + data.len() as u8, 2, 1, kind, key.0];
        event.extend(key.1);
        event.push(data.len() as u8);
        event.extend_from_slice(data);
        event.push(rssi as u8);
        event
    }
}

impl super::Controller {
    pub(super) fn scan_pair(&mut self, ad: Advertisement, rssi: i8) -> Result<Vec<u8>, String> {
        if ad.address_type > 1 || ad.data.len() > 31 || ad.scan_response.len() > 31 {
            return Err("invalid external LE advertising report".into());
        }
        let pdu = |kind, data: &[u8]| {
            let mut bytes = vec![kind | (ad.address_type << 6), 6 + data.len() as u8];
            bytes.extend(ad.address);
            bytes.extend_from_slice(data);
            bytes
        };
        let (mut events, request) = self.scan_pdu(&pdu(0, &ad.data), rssi)?;
        if request.is_some() {
            events.extend(self.scan_pdu(&pdu(4, &ad.scan_response), rssi)?.0);
        }
        Ok(events)
    }

    /// True during a scan, including idle time between listening windows.
    pub fn scanning(&self) -> bool {
        self.scan.enabled
    }

    /// Listening channel at a time relative to the start of this scan, or
    /// None while disabled or between windows. Does not advance radio time.
    pub fn scan_channel_at(&self, elapsed_us: u64) -> Option<u8> {
        self.scan.channel(elapsed_us)
    }

    /// Present a packet at its start time in microseconds since scan enable.
    /// Successive inputs must be chronological. A request expires when its
    /// window closes, even when no input arrives until the same channel recurs.
    pub fn scan_pdu_at(
        &mut self,
        elapsed_us: u64,
        channel: u8,
        pdu: &[u8],
        rssi: i8,
    ) -> Result<super::ScanOutput, String> {
        if !(37..=39).contains(&channel) || elapsed_us < self.scan.elapsed_us {
            return Err("invalid LE scan channel or nonmonotonic timestamp".into());
        }
        if !self.scan.enabled {
            return Ok((Vec::new(), None));
        }
        let tuned = self.scan.channel(elapsed_us);
        if tuned != Some(channel) {
            self.advance_scan(elapsed_us);
            return Ok((Vec::new(), None));
        }
        self.receive_scan(pdu, rssi, Some(elapsed_us))
    }

    fn advance_scan(&mut self, elapsed_us: u64) {
        let scan = &mut self.scan;
        let period = scan.interval_us();
        if scan.backoff.pending.is_some()
            && (elapsed_us / period != scan.elapsed_us / period
                || scan.channel(elapsed_us).is_none())
        {
            scan.backoff.finish(false, self.config.address);
        }
        scan.elapsed_us = elapsed_us;
    }

    /// Receive a legacy advertising-channel PDU (header and payload) in a
    /// scan window. Returns UART H4 events and an optional outgoing SCAN_REQ.
    /// Deliver a SCAN_RSP as the next PDU if the advertiser replies.
    pub fn scan_pdu(&mut self, pdu: &[u8], rssi: i8) -> Result<super::ScanOutput, String> {
        self.receive_scan(pdu, rssi, None)
    }

    fn receive_scan(
        &mut self,
        pdu: &[u8],
        rssi: i8,
        elapsed_us: Option<u64>,
    ) -> Result<super::ScanOutput, String> {
        if !(8..=39).contains(&pdu.len())
            || usize::from(pdu[1]) != pdu.len() - 2
            || !matches!(rssi, -127..=20 | 127)
        {
            return Err("invalid external LE advertising report".into());
        }
        // Link Layer PDU type to HCI LE Advertising Report event type.
        let kind = match pdu[0] & 0x0f {
            0 => 0, // ADV_IND
            6 => 2, // ADV_SCAN_IND
            2 => 3, // ADV_NONCONN_IND
            4 => 4, // SCAN_RSP
            _ => return Err("unsupported legacy LE scanning PDU".into()),
        };
        let key = (
            (pdu[0] >> 6) & 1,
            pdu[2..8].try_into().expect("validated PDU length"),
        );
        if !valid_address(key.0, key.1) {
            return Err("invalid advertiser address".into());
        }
        // Reject malformed input before advancing the clock or backoff.
        if let Some(elapsed_us) = elapsed_us {
            self.advance_scan(elapsed_us);
        }
        let scan = &mut self.scan;
        if !scan.enabled {
            return Ok((Vec::new(), None));
        }
        let matched = kind == 4 && scan.backoff.pending == Some(key);
        if scan.backoff.pending.is_some() {
            scan.backoff.finish(matched, self.config.address);
        }
        if (kind == 4 && !matched)
            || (scan.accepted_only && !self.accept_list.contains(key.0, key.1))
        {
            return Ok((Vec::new(), None));
        }
        let mut request = None;
        if scan.active && matches!(kind, 0 | 2) && scan.backoff.request(key) {
            let scanner = if scan.random {
                self.random_address.expect("validated scanning")
            } else {
                self.config.address
            };
            let mut bytes = vec![3 | (u8::from(scan.random) << 6) | (key.0 << 7), 12];
            bytes.extend(scanner);
            bytes.extend(key.1);
            request = Some(bytes);
        }
        let events = if self.event_mask & super::LE_META != 0 && self.le_mask & 2 != 0 {
            scan.report(key, kind, &pdu[8..], rssi)
        } else {
            Vec::new()
        };
        Ok((events, request))
    }

    /// Exchange legacy SCAN_REQ and SCAN_RSP Link Layer PDUs (header and
    /// payload only). The peer supplies requests in the advertising window.
    /// A discarded request gets no response, including on the HCI transport.
    /// Bluetooth Core Vol 6 Part B §§2.3.2 and 4.3.2.
    pub fn scan_request(&self, pdu: &[u8]) -> Option<Vec<u8>> {
        let advertiser = self.advertising_address()?;
        if pdu.len() != 14 || pdu[0] & 0x0f != 0x03 || pdu[1] != 12 {
            return None;
        }
        let tx_add = (pdu[0] >> 6) & 1;
        let rx_add = pdu[0] >> 7;
        let scanner = pdu[2..8].try_into().ok()?;
        if rx_add != self.own_address_type
            || pdu[8..] != advertiser
            || !valid_address(tx_add, scanner)
            || (self.filter_scan_requests && !self.accept_list.contains(tx_add, scanner))
        {
            return None;
        }
        let mut response = vec![0x04 | (rx_add << 6), 6 + self.scan_response.len() as u8];
        response.extend(advertiser);
        response.extend_from_slice(&self.scan_response);
        Some(response)
    }
}
