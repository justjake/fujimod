//! Legacy ADV_IND events. Bluetooth Core 5.4 Vol 6 Part B §§4.1.1,
//! 4.2.1, 4.4.2.2.1 and 4.4.2.3.
use super::{Central, Controller, address_valid};
use serde::{Deserialize, Serialize};

/// One transmission relative to the start of legacy advertising.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdvertisingPacket {
    pub elapsed_us: u64,
    pub channel: u8,
    /// ADV_IND header and payload, without preamble, access address or CRC.
    pub pdu: Vec<u8>,
    /// Nominal time to start a SCAN_REQ or connection request.
    pub request_us: u64,
}

// Simulation policy: ascending channel indices, with enough space for a
// maximum-size ADV_IND, SCAN_REQ and SCAN_RSP exchange on each channel.
const CHANNEL_STEP_US: u64 = 2_000;
const IFS_US: u64 = 150;

fn enabled(channels: u8, channel: u8) -> bool {
    (37..=39).contains(&channel) && channels & (1 << (channel - 37)) != 0
}

#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Transmission {
    event_us: u64,
    channel: u8,
    // The host can change advertising data after transmitting the packet.
    data_len: u8,
    open: bool,
}

impl Transmission {
    fn times(self, channels: u8) -> Option<(u64, u64)> {
        let first = 37 + channels.trailing_zeros() as u8;
        let slot = self.channel.checked_sub(first)?;
        let start = self
            .event_us
            .checked_add(u64::from(slot) * CHANNEL_STEP_US)?;
        // LE 1M: preamble (1), access address (4), header (2), AdvA (6),
        // advertising data and CRC (3), then one inter-frame space.
        let request = start.checked_add((16 + u64::from(self.data_len)) * 8 + IFS_US)?;
        Some((start, request))
    }

    pub(super) fn valid(self, channels: u8, interval: u16) -> bool {
        enabled(channels, self.channel)
            && self.data_len <= 31
            && (self.event_us == 0 || self.event_us >= u64::from(interval) * 625)
            && self.times(channels).is_some()
    }
}

impl Controller {
    /// Whether the host has enabled legacy advertising.
    pub fn advertising(&self) -> bool {
        self.advertising
    }

    pub(super) fn stop_advertising(&mut self) {
        self.advertising = false;
        self.transmission = None;
    }

    fn next_transmission(&self) -> Result<Option<Transmission>, String> {
        if !self.advertising {
            return Ok(None);
        }
        let first = 37 + self.channels.trailing_zeros() as u8;
        let (event_us, channel) = if let Some(tx) = self.transmission {
            if let Some(next) = (tx.channel + 1..=39).find(|&ch| enabled(self.channels, ch)) {
                (tx.event_us, next)
            } else {
                // Mix the event time and controller identity for reproducible
                // per-event jitter without consuming the host's LE Rand stream.
                let mut seed = [0; 8];
                seed[..6].copy_from_slice(&self.config.address);
                let mixed =
                    (tx.event_us ^ u64::from_le_bytes(seed)).wrapping_mul(0x9e37_79b9_7f4a_7c15);
                let delay = (mixed >> 32) % 10_001;
                let interval = u64::from(self.intervals[0]) * 625;
                (
                    tx.event_us
                        .checked_add(interval + delay)
                        .ok_or("advertising time overflow")?,
                    first,
                )
            }
        } else {
            (0, first)
        };
        let tx = Transmission {
            event_us,
            channel,
            data_len: self.data.len() as u8,
            open: true,
        };
        Ok(Some(tx))
    }

    /// Next packet start in microseconds since advertising was enabled.
    /// Reading the schedule leaves the current request opportunity open.
    pub fn peek_next_advertisement_time(&self) -> Result<Option<u64>, String> {
        self.next_transmission()?
            .map(|tx| {
                tx.times(self.channels)
                    .map(|(start, _)| start)
                    .ok_or_else(|| "advertising time overflow".into())
            })
            .transpose()
    }

    /// Advance one channel transmission. This closes the prior opportunity
    /// for a scan or connection request. No packet is emitted while disabled.
    pub fn next_advertisement(&mut self) -> Result<Option<AdvertisingPacket>, String> {
        let Some(address) = self.advertising_address() else {
            return Ok(None);
        };
        let tx = self.next_transmission()?.expect("enabled advertisement");
        let (elapsed_us, request_us) =
            tx.times(self.channels).ok_or("advertising time overflow")?;
        let mut pdu = vec![self.own_address_type << 6, 6 + tx.data_len];
        pdu.extend(address);
        pdu.extend_from_slice(&self.data);
        self.transmission = Some(tx);
        Ok(Some(AdvertisingPacket {
            elapsed_us,
            channel: tx.channel,
            pdu,
            request_us,
        }))
    }

    pub(super) fn take_request(&mut self, elapsed_us: u64, channel: u8) -> bool {
        let Some(tx) = self.transmission.as_mut() else {
            return false;
        };
        let Some((_, request)) = tx.times(self.channels) else {
            return false;
        };
        if elapsed_us > request.saturating_add(2) {
            tx.open = false;
        }
        if !tx.open || channel != tx.channel || elapsed_us.abs_diff(request) > 2 {
            return false;
        }
        tx.open = false;
        true
    }

    /// Receive a SCAN_REQ on the channel of the last ADV_IND. The returned
    /// SCAN_RSP uses that same channel.
    pub fn scan_request_at(&mut self, elapsed_us: u64, channel: u8, pdu: &[u8]) -> Option<Vec<u8>> {
        if !self.take_request(elapsed_us, channel) {
            return None;
        }
        self.scan_request(pdu)
    }

    /// Addressed connection attempt using the existing virtual public-address
    /// central and fixed link parameters. Returns H4 bytes for the host UART.
    pub fn connect_at(
        &mut self,
        elapsed_us: u64,
        channel: u8,
        initiator: [u8; 6],
        target_type: u8,
        target: [u8; 6],
    ) -> Result<Vec<u8>, String> {
        if !address_valid(initiator) || initiator == self.config.address {
            return Err("invalid Bluetooth initiator address".into());
        }
        if !self.take_request(elapsed_us, channel)
            || target_type != self.own_address_type
            || self.advertising_address() != Some(target)
        {
            return Ok(Vec::new());
        }
        self.central(Central::Connect { address: initiator })
    }
}
