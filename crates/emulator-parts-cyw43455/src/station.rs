//! An open, already associated station at the WLAN function 2 FIFO.
//! The caller supplies complete host transfers and elapsed milliseconds.
//! No boot, association, host MMIO, or CPU state is synthesized here.
use crate::{
    control,
    wire::{self, BdcHeader, Channel, SdpcmHeader},
};
use fujimod_emulator_parts_wifi_network::virtual_network::{AccessPoint, Network};
use std::collections::VecDeque;

// Virtual queue policy. At most eight host frames may be sent before
// consuming a window update. Each reply advertises the next exclusive edge.
const WINDOW: u8 = 8;
const QUEUE: usize = 32;
const MAX_ETHERNET: usize = 1514;
const MAX_TRANSFER: usize = 16 * 1024;

pub struct Station {
    mac: [u8; 6],
    ap: AccessPoint,
    network: Network,
    now_ms: u64,
    host_sequence: u8,
    device_sequence: u8,
    window: u8,
    fifo: VecDeque<Vec<u8>>,
    offset: usize,
    dropped: u64,
}

impl Station {
    /// Bind a simulated station to a declared open network for data-path tests.
    pub fn associated(mac: [u8; 6], ap: AccessPoint) -> Result<Self, String> {
        ap.validate()?;
        if ap.wpa2_passphrase.is_some() {
            return Err("preassociated station requires an open network".into());
        }
        if mac == [0; 6]
            || mac[0] & 1 != 0
            || mac == ap.bssid
            || ap.pc.as_ref().is_some_and(|pc| pc.mac == mac)
        {
            return Err("invalid or conflicting station MAC".into());
        }
        Ok(Self {
            mac,
            ap,
            network: Network::default(),
            now_ms: 0,
            host_sequence: 0,
            device_sequence: 0,
            window: WINDOW,
            fifo: VecDeque::new(),
            offset: 0,
            dropped: 0,
        })
    }

    pub fn pending(&self) -> bool {
        !self.fifo.is_empty()
    }

    /// Received Ethernet frames discarded because of oversize or FIFO pressure.
    pub fn dropped(&self) -> u64 {
        self.dropped
    }

    pub fn next_poll_ms(&self) -> Option<u64> {
        self.network.next_poll_ms()
    }

    /// Poll virtual peers even when the station sends no new traffic.
    pub fn poll(&mut self, now_ms: u64) -> Result<(), String> {
        if now_ms < self.now_ms {
            return Err("network time moved backwards".into());
        }
        self.now_ms = now_ms;
        for ethernet in self.network.poll(&self.ap, now_ms) {
            self.receive(&ethernet);
        }
        Ok(())
    }

    /// One unaggregated SDPCM frame. Check all fallible inputs before
    /// transferring ownership to the network or advancing sequence numbers.
    pub fn write(&mut self, bytes: &[u8], now_ms: u64) -> Result<(), String> {
        if now_ms < self.now_ms {
            return Err("network time moved backwards".into());
        }
        if bytes.len() > MAX_TRANSFER || self.fifo.len() >= QUEUE {
            return Err("WLAN transfer too large or receive FIFO full".into());
        }
        let (frame, used) = wire::decode_sdpcm(bytes)
            .map_err(|e| e.to_string())?
            .ok_or("empty host SDPCM transfer")?;
        // A transfer may round up to a word or an SDIO block. Padding is opaque.
        if bytes.len() != used
            && ![4, 8, 16, 32, 64, 128, 256, 512]
                .into_iter()
                .any(|block| used.next_multiple_of(block) == bytes.len())
        {
            return Err("unsupported SDIO transfer padding".into());
        }
        let h = frame.header;
        if h.sequence != self.host_sequence || self.host_sequence == self.window {
            return Err("SDPCM host sequence or credit violation".into());
        }
        if h.next_length_units != 0 || h.flow_control != 0 || h.transmit_window != 0 {
            return Err("unsupported host flow control".into());
        }
        match h.channel {
            Channel::Control => {
                let reply = control::reply(frame.payload, self.mac)?;
                self.host_sequence = self.host_sequence.wrapping_add(1);
                self.enqueue(Channel::Control, &reply);
            }
            Channel::Data => {
                let packet = wire::decode_bdc(frame.payload).map_err(|e| e.to_string())?;
                if packet.header.interface != 0
                    || packet.header.checksum_requested
                    || packet.header.checksum_verified
                    || packet.ethernet.len() > MAX_ETHERNET
                    || packet.ethernet[6..12] != self.mac
                {
                    return Err("unsupported BDC station frame".into());
                }
                self.host_sequence = self.host_sequence.wrapping_add(1);
                let replies = self.network.receive(&self.ap, packet.ethernet, now_ms);
                let pending = self.fifo.len();
                for ethernet in replies {
                    self.receive(&ethernet);
                }
                if self.fifo.len() == pending {
                    // Header-only data supplies credits even for one-way traffic.
                    self.enqueue(Channel::Data, &[]);
                }
            }
            Channel::Event => return Err("host cannot transmit firmware events".into()),
        }
        self.now_ms = now_ms;
        Ok(())
    }

    fn receive(&mut self, ethernet: &[u8]) {
        if !(14..=MAX_ETHERNET).contains(&ethernet.len()) || self.fifo.len() >= QUEUE {
            self.dropped = self.dropped.saturating_add(1);
            return;
        }
        let mut payload = [0; MAX_ETHERNET + 4];
        let size = wire::encode_bdc(
            BdcHeader {
                priority: 0,
                interface: 0,
                checksum_requested: false,
                checksum_verified: false,
            },
            ethernet,
            &mut payload,
        )
        .expect("bounded Ethernet frame");
        self.enqueue(Channel::Data, &payload[..size]);
    }

    fn enqueue(&mut self, channel: Channel, payload: &[u8]) {
        let mut packet = vec![0; 12 + payload.len()];
        let header = SdpcmHeader {
            sequence: self.device_sequence,
            channel,
            next_length_units: 0,
            flow_control: 0,
            transmit_window: self.host_sequence.wrapping_add(WINDOW),
        };
        wire::encode_sdpcm(header, &[], payload, &mut packet).expect("bounded reply");
        self.device_sequence = self.device_sequence.wrapping_add(1);
        self.fifo.push_back(packet);
    }

    /// Read one frame or a prefix of it, returning zeros for an empty FIFO
    /// and padding the final fragment without consuming the following frame.
    pub fn read(&mut self, out: &mut [u8]) -> Result<(), String> {
        if out.is_empty() || out.len() > MAX_TRANSFER {
            return Err("invalid WLAN read extent".into());
        }
        out.fill(0);
        if let Some(frame) = self.fifo.front() {
            let take = out.len().min(frame.len() - self.offset);
            out[..take].copy_from_slice(&frame[self.offset..self.offset + take]);
            self.offset += take;
            if self.offset == frame.len() {
                self.window = frame[9];
                self.fifo.pop_front();
                self.offset = 0;
            }
        }
        Ok(())
    }
}
