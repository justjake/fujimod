//! Legacy CONNECT_IND. Bluetooth Core 5.4 Vol 6 Part B §§2.1.2,
//! 2.3.3.1, 4.4.2.3, 4.5.1–4.5.3 and 4.5.8.
use super::{Controller, address_valid, random_address_valid, word};
use serde::{Deserialize, Serialize};

/// Link parameters received in a legacy CONNECT_IND, in wire units.
/// Interval and window fields use 1.25 ms units. Timeout uses 10 ms units.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConnectionParameters {
    pub initiator: [u8; 6],
    pub initiator_type: u8,
    pub access_address: u32,
    pub crc_init: [u8; 3],
    pub window_size: u8,
    pub window_offset: u16,
    pub interval: u16,
    pub latency: u16,
    pub timeout: u16,
    pub channel_map: [u8; 5],
    pub hop_increment: u8,
    pub clock_accuracy: u8,
}

fn valid_access_address(aa: u32) -> bool {
    // The high bit has no neighbor above it. The five highest remaining
    // bits are the transitions within the most significant six bits.
    let transitions = (aa ^ (aa >> 1)) & 0x7fff_ffff;
    (aa ^ 0x8e89_bed6).count_ones() > 1
        && aa != aa.rotate_left(8)
        && transitions.count_ones() <= 24
        && (transitions >> 26).count_ones() >= 2
        && (0..=25).all(|shift| !matches!((aa >> shift) & 0x7f, 0 | 0x7f))
}

impl ConnectionParameters {
    fn parse(pdu: &[u8]) -> Option<Self> {
        if pdu.len() != 36 || pdu[0] & 0x0f != 5 || pdu[1] != 34 {
            return None;
        }
        let mut channel_map: [u8; 5] = pdu[30..35].try_into().ok()?;
        channel_map[4] &= 0x1f; // Bits 37–39 are RFU.
        let parameters = Self {
            initiator: pdu[2..8].try_into().ok()?,
            initiator_type: (pdu[0] >> 6) & 1,
            access_address: u32::from_le_bytes(pdu[14..18].try_into().ok()?),
            crc_init: pdu[18..21].try_into().ok()?,
            window_size: pdu[21],
            window_offset: word(&pdu[22..]),
            interval: word(&pdu[24..]),
            latency: word(&pdu[26..]),
            timeout: word(&pdu[28..]),
            channel_map,
            hop_increment: pdu[35] & 31,
            clock_accuracy: pdu[35] >> 5,
        };
        parameters.valid().then_some(parameters)
    }

    fn valid(&self) -> bool {
        let valid_peer = match self.initiator_type {
            0 => address_valid(self.initiator),
            1 => random_address_valid(self.initiator),
            _ => false,
        };
        valid_peer
            && valid_access_address(self.access_address)
            && (6..=3200).contains(&self.interval)
            && (1..=8).contains(&self.window_size)
            && u16::from(self.window_size) < self.interval
            && self.window_offset <= self.interval
            && self.latency <= 499
            && (10..=3200).contains(&self.timeout)
            // Initial subrate factor is one. Supervision timeout must be
            // strictly greater than twice (latency + 1) connection intervals.
            && u32::from(self.timeout) * 4 > (u32::from(self.latency) + 1) * u32::from(self.interval)
            && self.channel_map[4] <= 0x1f
            && self.channel_map.iter().map(|b| b.count_ones()).sum::<u32>() >= 2
            && (5..=16).contains(&self.hop_increment)
            && self.clock_accuracy <= 7
    }

    /// Data channel for a zero-based event number since connection creation.
    /// ADV_IND advertises algorithm #1, regardless of the peer's ChSel bit.
    pub fn data_channel(&self, event: u64) -> Option<u8> {
        let unmapped = (((event % 37 + 1) * u64::from(self.hop_increment)) % 37) as u8;
        let used = |ch: &u8| self.channel_map[usize::from(*ch / 8)] & (1 << (*ch % 8)) != 0;
        if used(&unmapped) {
            return Some(unmapped);
        }
        let mut channels = (0..37).filter(used);
        let index = usize::from(unmapped).checked_rem(channels.clone().count())?;
        channels.nth(index)
    }
}

impl Controller {
    /// Parameters are present only for a connection established from a raw PDU.
    pub fn connection_parameters(&self) -> Option<&ConnectionParameters> {
        self.parameters.as_ref()
    }

    pub(super) fn valid_connection(&self) -> bool {
        match (self.connected, self.parameters) {
            (None, parameters) => parameters.is_none(),
            (Some(peer), None) => {
                !self.advertising && address_valid(peer) && peer != self.config.address
            }
            (Some(peer), Some(params)) => {
                !self.advertising
                    && params.initiator == peer
                    && params.valid()
                    && (params.initiator_type != 0 || peer != self.config.address)
            }
        }
    }

    /// Receive a legacy CONNECT_IND header and payload at the advertised
    /// request instant. Malformed inputs leave the radio unchanged. Missed
    /// or filtered requests produce no H4 bytes.
    pub fn connect_ind_at(
        &mut self,
        elapsed_us: u64,
        channel: u8,
        pdu: &[u8],
    ) -> Result<Vec<u8>, String> {
        let parameters = ConnectionParameters::parse(pdu).ok_or("invalid legacy CONNECT_IND")?;
        let Some(advertiser) = self.advertising_address() else {
            return Ok(Vec::new());
        };
        let timer = super::supervision::Supervision::new(elapsed_us, &parameters)?;
        if !self.take_request(elapsed_us, channel)
            || pdu[0] >> 7 != self.own_address_type
            || pdu[8..14] != advertiser
            || (parameters.initiator_type == 0 && parameters.initiator == self.config.address)
            || (parameters.initiator_type == self.own_address_type
                && parameters.initiator == advertiser)
        {
            return Ok(Vec::new());
        }
        let response = self.accept_connection(parameters.initiator, Some(parameters));
        if self.parameters.is_some() {
            self.supervision = Some(timer);
        }
        Ok(response)
    }

    pub(super) fn accept_connection(
        &mut self,
        peer: [u8; 6],
        parameters: Option<ConnectionParameters>,
    ) -> Vec<u8> {
        // Preserve the fixed virtual link used by Central::Connect.
        let (kind, interval, latency, timeout, accuracy) =
            parameters.map_or((0, 24, 0, 200, 0), |p| {
                (
                    p.initiator_type,
                    p.interval,
                    p.latency,
                    p.timeout,
                    p.clock_accuracy,
                )
            });
        if self.filter_connections && !self.accept_list.contains(kind, peer) {
            return Vec::new();
        }
        self.stop_advertising();
        self.connected = Some(peer);
        self.parameters = parameters;
        if !self.reports_connection() {
            return Vec::new();
        }
        // HCI LE Connection Complete, Vol 4 Part E §7.7.65.1.
        let mut event = vec![4, 0x3e, 19, 1, 0, 1, 0, 1, kind];
        event.extend(peer);
        event.extend(interval.to_le_bytes());
        event.extend(latency.to_le_bytes());
        event.extend(timeout.to_le_bytes());
        event.push(accuracy);
        event
    }
}
