//! Station and primary AP traffic at the WLAN function 2 FIFO.
//! The caller supplies complete host transfers and elapsed milliseconds.
//! Dynamic AP traffic requires a peer authenticated and associated over the radio.
use crate::{
    control,
    wire::{self, BdcHeader, Channel, SdpcmHeader},
};
use fujimod_emulator_devices::checkpoint::Checkpoint;
use fujimod_emulator_parts_wifi_network::virtual_network::{AccessPoint, Network};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

// Virtual queue policy. At most eight host frames may be sent before
// consuming a window update. Each reply advertises the next exclusive edge.
const WINDOW: u8 = 8;
const QUEUE: usize = 32;
const MAX_ETHERNET: usize = 1514;
const MAX_TRANSFER: usize = 16 * 1024;

#[derive(Serialize, Deserialize)]
struct Frame(#[serde(with = "fujimod_emulator_devices::checkpoint::bytes")] Vec<u8>);

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Station {
    mac: [u8; 6],
    #[serde(default)]
    firmware: control::Firmware,
    link: Option<(AccessPoint, Network)>,
    now_ms: u64,
    host_sequence: u8,
    device_sequence: u8,
    window: u8,
    fifo: VecDeque<Frame>,
    // Separate bounded queue for radio delivery, independent of host credits.
    #[serde(default)]
    downlink: VecDeque<Frame>,
    #[serde(default)]
    last_uplink: Option<u16>,
    offset: usize,
    dropped: u64,
}

impl Station {
    pub fn compatible(&self, other: &Self) -> Result<(), String> {
        if self.mac != other.mac
            || self.link.as_ref().map(|l| &l.0) != other.link.as_ref().map(|l| &l.0)
        {
            return Err("station checkpoint configuration differs".into());
        }
        other.validate_state()
    }
    pub fn validate_state(&self) -> Result<(), String> {
        self.firmware.validate(self.now_ms, self.mac)?;
        if let Some((ap, network)) = &self.link {
            network.validate_checkpoint_state(ap)?;
        }
        if self.link.is_some() && self.firmware.next_beacon_ms().is_some() {
            return Err("preassociated station cannot also host a BSS".into());
        }
        if self.downlink.len() > QUEUE || self.last_uplink.is_some_and(|seq| seq >= 4096) {
            return Err("invalid saved AP data queue".into());
        }
        if !self.downlink.is_empty() || self.last_uplink.is_some() {
            let peer = self
                .associated_peer()
                .ok_or("saved AP traffic without a peer")?;
            let mut last = [0; 2];
            for Frame(packet) in &self.downlink {
                if packet.get(1).is_some_and(|flags| flags & 0x40 != 0) {
                    let group = packet.get(4).is_some_and(|da| da & 1 != 0);
                    let key = self
                        .firmware
                        .installed_key(group)
                        .ok_or("protected downlink without a transmit key")?;
                    let counter = &mut last[usize::from(group)];
                    let (pn, clear) =
                        wire::ccmp::unprotect(&key.material, key.id, *counter, packet)?;
                    if pn > key.tx_pn
                        || self.firmware.installed_key(false).is_none()
                        || wire::data::to_peer(self.mac, peer, &clear)?.is_none()
                    {
                        return Err("invalid saved protected downlink".into());
                    }
                    *counter = pn;
                } else {
                    let ethernet = wire::data::to_peer(self.mac, peer, packet)?
                        .ok_or("invalid saved AP data destination")?;
                    if !self.permits_plaintext(&ethernet, peer) {
                        return Err("unauthorized saved AP data".into());
                    }
                }
            }
        }
        if self.fifo.len() > QUEUE
            || self.window.wrapping_sub(self.host_sequence) > WINDOW
            || (self.fifo.is_empty() && self.offset != 0)
        {
            return Err("invalid station checkpoint queue or credits".into());
        }
        let mut expected = self.device_sequence.wrapping_sub(self.fifo.len() as u8);
        for (index, Frame(bytes)) in self.fifo.iter().enumerate() {
            if bytes.len() > MAX_ETHERNET + 16 {
                return Err("oversized saved frame".into());
            }
            let (frame, used) = wire::decode_sdpcm(bytes)
                .map_err(|e| e.to_string())?
                .ok_or("empty saved frame")?;
            if used != bytes.len()
                || !frame.padding.is_empty()
                || frame.header.sequence != expected
                || frame.header.next_length_units != 0
                || frame.header.flow_control != 0
                || (self.link.is_some() && frame.header.channel == Channel::Event)
                || (index == 0 && self.offset >= bytes.len())
            {
                return Err("invalid saved station frame".into());
            }
            if frame.header.channel == Channel::Event
                || (frame.header.channel == Channel::Data && !frame.payload.is_empty())
            {
                let data = wire::decode_bdc(frame.payload).map_err(|e| e.to_string())?;
                if frame.header.channel == Channel::Event {
                    if data.header.priority != 0 {
                        return Err("invalid event priority".into());
                    }
                    control::radio::validate_event(data.ethernet, self.mac)?;
                }
                if self.link.is_none() && frame.header.channel == Channel::Data {
                    // Frames already accepted into the host FIFO survive AP
                    // shutdown and filter changes. Verify their wire shape.
                    let peer = data.ethernet[6..12].try_into().unwrap();
                    wire::data::from_peer(self.mac, peer, data.ethernet, 0)?;
                    if data.header.priority != 0 {
                        return Err("invalid AP data priority".into());
                    }
                }
                if data.header.interface != 0
                    || data.header.checksum_requested
                    || data.header.checksum_verified
                {
                    return Err("invalid saved BDC metadata".into());
                }
            }
            if self
                .host_sequence
                .wrapping_sub(frame.header.transmit_window.wrapping_sub(WINDOW))
                > WINDOW
            {
                return Err("invalid saved credit window".into());
            }
            if frame.header.channel == Channel::Control && self.link.is_none() {
                control::validate_unassociated_reply(frame.payload, self.mac)?;
            } else if frame.header.channel == Channel::Control {
                let p = frame.payload;
                if p.len() != 20 && p.len() != 22 {
                    return Err("invalid saved control response".into());
                }
                let cmd = u32::from_le_bytes(p[..4].try_into().unwrap());
                let expected: &[u8] = match cmd {
                    0 => &[0x77, 0x6c, 0xe4, 0x14],
                    1 => &[2, 0, 0, 0],
                    262 => &self.mac,
                    _ => return Err("unsupported saved control response".into()),
                };
                if p[16..] != *expected
                    || p[4..8] != (expected.len() as u32).to_le_bytes()
                    || p[8..10] != [0; 2]
                    || p[12..16] != [0; 4]
                {
                    return Err("invalid saved control response fields".into());
                }
            }
            expected = expected.wrapping_add(1);
        }
        Ok(())
    }
    pub fn checkpoint(&self) -> Result<Checkpoint, String> {
        self.validate_state()?;
        Checkpoint::encode("cyw43455-station-v1", self)
    }
    fn decode(&self, saved: &Checkpoint) -> Result<Self, String> {
        if !saved.children().is_empty() || !saved.blobs().is_empty() {
            return Err("unexpected station checkpoint attachments".into());
        }
        let other = saved.decode("cyw43455-station-v1")?;
        self.compatible(&other)?;
        Ok(other)
    }
    pub fn validate_checkpoint(&self, saved: &Checkpoint) -> Result<(), String> {
        self.decode(saved).map(drop)
    }
    pub fn restore_checkpoint(&mut self, saved: &Checkpoint) -> Result<(), String> {
        *self = self.decode(saved)?;
        Ok(())
    }
    /// Bind a simulated station to a declared open network for data-path tests.
    pub fn associated(mac: [u8; 6], ap: AccessPoint) -> Result<Self, String> {
        ap.validate()?;
        if ap.wpa2_passphrase.is_some() {
            return Err("preassociated station requires an open network".into());
        }
        if mac == ap.bssid || ap.pc.as_ref().is_some_and(|pc| pc.mac == mac) {
            return Err("invalid or conflicting station MAC".into());
        }
        let mut station = Self::unassociated(mac)?;
        station.link = Some((ap, Network::default()));
        Ok(station)
    }

    /// A local control endpoint. No Ethernet traffic is accepted until
    /// an access point exists.
    pub fn unassociated(mac: [u8; 6]) -> Result<Self, String> {
        if mac == [0; 6] || mac[0] & 1 != 0 {
            return Err("invalid station MAC".into());
        }
        Ok(Self {
            mac,
            firmware: control::Firmware::default(),
            link: None,
            now_ms: 0,
            host_sequence: 0,
            device_sequence: 0,
            window: WINDOW,
            fifo: VecDeque::new(),
            downlink: VecDeque::new(),
            last_uplink: None,
            offset: 0,
            dropped: 0,
        })
    }

    // DHD and brcmfmac start at sequence 255 with one available credit.
    // The first response advertises the normal window after wraparound.
    // https://android.googlesource.com/kernel/amlogic-tv-modules/dhd-driver/+/refs/tags/android-tv-10.0.0_r0.1/bcmdhd.100.10.315.x/dhd_sdio.c#7977
    // https://github.com/torvalds/linux/blob/v6.18/drivers/net/wireless/broadcom/brcm80211/brcmfmac/sdio.c#L4470
    pub fn start_downloaded_transport(&mut self) {
        self.firmware.restart();
        self.clear_peer_traffic();
        self.fifo.clear();
        self.offset = 0;
        self.host_sequence = u8::MAX;
        self.device_sequence = 0;
        self.window = 0;
    }

    pub fn control_diagnostics(&self) -> Option<serde_json::Value> {
        self.link.is_none().then(|| self.firmware.diagnostics())
    }

    pub fn queued_frames(&self) -> usize {
        self.fifo.len()
    }

    pub fn pending(&self) -> bool {
        !self.fifo.is_empty()
    }

    /// Ethernet frames lost to absent association, oversize or FIFO pressure.
    pub fn dropped(&self) -> u64 {
        self.dropped
    }

    pub fn next_poll_ms(&self) -> Option<u64> {
        match &self.link {
            Some((_, network)) => network.next_poll_ms(),
            None if self.fifo.len() < QUEUE => {
                self.firmware.next_poll_ms().map(|at| at.max(self.now_ms))
            }
            None => None,
        }
    }

    /// Earliest guest millisecond to listen for the next primary BSS beacon.
    /// A receiver schedules this separately from host-side SDIO interrupts.
    pub fn next_beacon_ms(&self) -> Option<u64> {
        self.firmware.next_beacon_ms().map(|at| at.max(self.now_ms))
    }

    /// Receive at most one due management frame at the current station clock.
    /// Advance the clock with poll before observing the radio.
    pub fn beacon(&mut self) -> Result<Option<Vec<u8>>, String> {
        self.firmware.beacon(self.mac, self.now_ms)
    }

    /// Deliver a simulated peer probe at the current station clock. Frames
    /// include the 802.11 MAC header and omit the FCS.
    pub fn probe_response(
        &mut self,
        channel: u8,
        request: &[u8],
    ) -> Result<Option<Vec<u8>>, String> {
        self.firmware.probe(self.mac, self.now_ms, channel, request)
    }

    /// Deliver open authentication, association or peer teardown without FCS.
    /// Only a management reply consumes an AP sequence. A departure returns
    /// no reply but can enqueue a host indication and clear peer data state.
    pub fn association_response(
        &mut self,
        channel: u8,
        request: &[u8],
    ) -> Result<Option<Vec<u8>>, String> {
        let old = self.associated_peer();
        let answer =
            self.firmware
                .association(self.mac, channel, request, self.fifo.len() < QUEUE)?;
        if self.associated_peer() != old {
            self.clear_peer_traffic();
        }
        if let Some(frame) = answer.indication {
            self.enqueue_ethernet(Channel::Event, &frame);
        }
        Ok(answer.response)
    }

    /// Association alone does not authorize network traffic on a protected BSS.
    /// Until pairwise keys are installed, only the uncontrolled port can pass
    /// unicast EAPOL between this peer and the AP. No plaintext bridging.
    fn permits_plaintext(&self, ethernet: &[u8], destination: [u8; 6]) -> bool {
        !self.firmware.protected()
            || (self.firmware.installed_key(false).is_none()
                && ethernet.get(..6) == Some(&destination)
                && ethernet.get(12..14) == Some(&[0x88, 0x8e]))
    }

    /// MAC address of the peer associated with the primary BSS.
    pub fn associated_peer(&self) -> Option<[u8; 6]> {
        self.firmware.associated_peer()
    }

    fn clear_peer_traffic(&mut self) {
        self.downlink.clear();
        self.last_uplink = None;
    }

    /// Pop one From DS data MPDU without FCS, in host transmission order.
    pub fn take_data(&mut self) -> Option<Vec<u8>> {
        self.downlink.pop_front().map(|frame| frame.0)
    }

    /// Deliver a To DS data MPDU from the associated peer. A duplicate
    /// retry, filtered frame or unrelated radio transmission has no host IRQ.
    pub fn receive_data(&mut self, channel: u8, mpdu: &[u8]) -> Result<bool, String> {
        let Some(peer) = self
            .associated_peer()
            .filter(|_| self.firmware.on_channel(channel))
        else {
            return Ok(false);
        };
        let encrypted = mpdu.get(1).is_some_and(|flags| flags & 0x40 != 0);
        let clear;
        let (packet, received_pn) = if encrypted {
            let Some(key) = self.firmware.rx_key() else {
                return Ok(false);
            };
            // Replay and integrity failures are silent radio drops. Do not
            // advance the receive counter until the peer address also matches.
            let Ok((pn, bytes)) = wire::ccmp::unprotect(&key.material, key.id, key.rx_pn, mpdu)
            else {
                return Ok(false);
            };
            clear = bytes;
            (&clear[..], Some(pn))
        } else {
            (mpdu, None)
        };
        let Some(ethernet) = wire::data::to_ap(self.mac, peer, packet)? else {
            return Ok(false);
        };
        if let Some(pn) = received_pn {
            self.firmware.rx_key().expect("verified receive key").rx_pn = pn;
        } else if !self.permits_plaintext(&ethernet, self.mac) {
            return Ok(false);
        }
        let sequence = u16::from_le_bytes([mpdu[22], mpdu[23]]) >> 4;
        if mpdu[1] & 8 != 0 && self.last_uplink == Some(sequence) {
            return Ok(false);
        }
        if !self.firmware.accepts(self.mac, &ethernet) {
            return Ok(false);
        }
        if self.fifo.len() == QUEUE {
            self.dropped = self.dropped.saturating_add(1);
            return Ok(false);
        }
        self.last_uplink = Some(sequence);
        self.receive(&ethernet);
        Ok(true)
    }

    /// Poll virtual peers even when the station sends no new traffic.
    pub fn poll(&mut self, now_ms: u64) -> Result<(), String> {
        if now_ms < self.now_ms {
            return Err("network time moved backwards".into());
        }
        self.now_ms = now_ms;
        let Some((ap, network)) = &mut self.link else {
            if self.fifo.len() < QUEUE
                && let Some(frame) = self.firmware.poll(now_ms, self.mac)?
            {
                self.enqueue_ethernet(Channel::Event, &frame);
            }
            return Ok(());
        };
        for ethernet in network.poll(ap, now_ms) {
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
            return Err(format!(
                "SDPCM sequence {}, expected {} with exclusive credit limit {}",
                h.sequence, self.host_sequence, self.window
            ));
        }
        if h.next_length_units != 0 || h.flow_control != 0 || h.transmit_window != 0 {
            return Err("unsupported host flow control".into());
        }
        match h.channel {
            Channel::Control => {
                let reply = if self.link.is_some() {
                    control::reply(frame.payload, self.mac)?
                } else {
                    let reply = self.firmware.reply(frame.payload, self.mac, now_ms)?;
                    if self.firmware.take_keys_changed() || self.associated_peer().is_none() {
                        self.clear_peer_traffic();
                    }
                    reply
                };
                self.host_sequence = self.host_sequence.wrapping_add(1);
                self.enqueue(Channel::Control, &reply);
            }
            Channel::Data => {
                let packet = wire::decode_bdc(frame.payload).map_err(|e| e.to_string())?;
                // From-DS frames carry the AP transmitter in address two and
                // the original Ethernet sender in address three. An AP can
                // bridge a unicast source, but EAPOL belongs to the AP itself.
                let bridged = self.associated_peer().is_some()
                    && packet.ethernet[12..14] != [0x88, 0x8e]
                    && packet.ethernet[6] & 1 == 0
                    && packet.ethernet[6..12] != [0; 6];
                if packet.header.interface != 0
                    || packet.header.checksum_requested
                    || packet.header.checksum_verified
                    || packet.ethernet.len() > MAX_ETHERNET
                    || !bridged && packet.ethernet[6..12] != self.mac
                {
                    return Err(format!(
                        "unsupported BDC station frame: {:?}, {} Ethernet bytes, type {:#06x}, local source {}",
                        packet.header,
                        packet.ethernet.len(),
                        u16::from_be_bytes([packet.ethernet[12], packet.ethernet[13]]),
                        packet.ethernet[6..12] == self.mac
                    ));
                }
                // Reject unsupported encodings before committing the host
                // sequence. With no peer or room, accept and count the drop.
                if let Some(peer) = self.associated_peer()
                    && self.downlink.len() < QUEUE
                    && (packet.ethernet[0] & 1 != 0 || packet.ethernet[..6] == peer)
                {
                    if !self.queue_peer_data(peer, packet.ethernet)? {
                        self.dropped = self.dropped.saturating_add(1);
                    }
                } else if self.link.is_none() {
                    self.dropped = self.dropped.saturating_add(1);
                }
                self.host_sequence = self.host_sequence.wrapping_add(1);
                let pending = self.fifo.len();
                if let Some((ap, network)) = &mut self.link {
                    for ethernet in network.receive(ap, packet.ethernet, now_ms) {
                        self.receive(&ethernet);
                    }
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

    fn queue_peer_data(&mut self, peer: [u8; 6], ethernet: &[u8]) -> Result<bool, String> {
        let group = ethernet[0] & 1 != 0;
        let encrypt = self.firmware.installed_key(false).is_some();
        if encrypt {
            if !self
                .firmware
                .installed_key(group)
                .is_some_and(|key| key.tx_pn < (1u64 << 48) - 1)
            {
                return Ok(false);
            }
        } else if !self.permits_plaintext(ethernet, peer) {
            return Ok(false);
        }
        let mut frame = self
            .firmware
            .transmit(self.mac, peer, ethernet)?
            .ok_or("associated peer without an active BSS")?;
        if encrypt {
            let key = self.firmware.tx_key(group).expect("checked transmit key");
            frame = wire::ccmp::protect(&key.material, key.id, key.tx_pn + 1, &frame)?;
            key.tx_pn += 1;
        }
        self.downlink.push_back(Frame(frame));
        Ok(true)
    }

    fn receive(&mut self, ethernet: &[u8]) {
        if !(14..=MAX_ETHERNET).contains(&ethernet.len()) || self.fifo.len() >= QUEUE {
            self.dropped = self.dropped.saturating_add(1);
            return;
        }
        self.enqueue_ethernet(Channel::Data, ethernet);
    }

    fn enqueue_ethernet(&mut self, channel: Channel, ethernet: &[u8]) {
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
        self.enqueue(channel, &payload[..size]);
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
        self.fifo.push_back(Frame(packet));
    }

    /// Read one frame or a prefix of it, returning zeros for an empty FIFO
    /// and padding the final fragment without consuming the following frame.
    pub fn read(&mut self, out: &mut [u8]) -> Result<(), String> {
        if out.is_empty() || out.len() > MAX_TRANSFER {
            return Err("invalid WLAN read extent".into());
        }
        out.fill(0);
        if let Some(Frame(frame)) = self.fifo.front() {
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
