//! Interface-zero DHD discovery before association. The profile advertises
//! no optional capabilities. Its version string identifies this emulator,
//! not a Broadcom firmware build. Configuration starts without a country.
//!
//! Public DHD 100.10.315.x protocol references:
//! - [CDC framing and flags](https://android.googlesource.com/kernel/amlogic-tv-modules/dhd-driver/+/refs/tags/android-tv-10.0.0_r0.1/bcmdhd.100.10.315.x/include/bcmcdc.h#36)
//! - [Request clipping](https://android.googlesource.com/kernel/amlogic-tv-modules/dhd-driver/+/refs/tags/android-tv-10.0.0_r0.1/bcmdhd.100.10.315.x/dhd_cdc.c#95) and [Ethernet ceiling](https://android.googlesource.com/kernel/amlogic-tv-modules/dhd-driver/+/refs/tags/android-tv-10.0.0_r0.1/bcmdhd.100.10.315.x/include/ethernet.h#73)
//! - [Response status](https://android.googlesource.com/kernel/amlogic-tv-modules/dhd-driver/+/refs/tags/android-tv-10.0.0_r0.1/bcmdhd.100.10.315.x/dhd_cdc.c#287) and [required length](https://android.googlesource.com/kernel/amlogic-tv-modules/dhd-driver/+/refs/tags/android-tv-10.0.0_r0.1/bcmdhd.100.10.315.x/dhd_cdc.c#466)
//! - [BCME status codes](https://android.googlesource.com/kernel/amlogic-tv-modules/dhd-driver/+/refs/tags/android-tv-10.0.0_r0.1/bcmdhd.100.10.315.x/include/bcmutils.h#365)
//! - [MAC and capabilities](https://android.googlesource.com/kernel/amlogic-tv-modules/dhd-driver/+/refs/tags/android-tv-10.0.0_r0.1/bcmdhd.100.10.315.x/dhd_linux.c#11743) and [version](https://android.googlesource.com/kernel/amlogic-tv-modules/dhd-driver/+/refs/tags/android-tv-10.0.0_r0.1/bcmdhd.100.10.315.x/dhd_linux.c#12633)
//! - [BSSID without association](https://android.googlesource.com/kernel/amlogic-tv-modules/dhd-driver/+/refs/tags/android-tv-10.0.0_r0.1/bcmdhd.100.10.315.x/dhd_common.c#4493)
use super::diagnostics::{Diagnostics, Exchange};
use super::{
    Framing, HEADER, ID_MASK, MAGIC, Request, SET, VERSION, bands, check_mac, events, regulatory,
    revision,
    scan::{Dwell, Scan},
    word,
};
use super::{ap, filter, keys, radio::Radio};
use crate::wire::rsn::Rsn;

const UP: u32 = 2;
const DOWN: u32 = 3;
const GET_UP: u32 = 162;
// WL_BSSTYPE_INFRA is the only supported mode for this station.
// https://android.googlesource.com/kernel/amlogic-tv-modules/dhd-driver/+/refs/tags/android-tv-10.0.0_r0.1/bcmdhd.100.10.315.x/include/wlioctl_defs.h#202
const GET_INFRA: u32 = 19;
const SET_INFRA: u32 = 20;
const INFRA: &[u8] = &1u32.to_le_bytes();
// The high half of WLC_SET_RADIO selects which disable bits to change.
// https://android.googlesource.com/kernel/amlogic-tv-modules/dhd-driver/+/refs/tags/android-tv-10.0.0_r0.1/bcmdhd.100.10.315.x/wl_cfg80211.c#1633
const GET_RADIO: u32 = 37;
const SET_RADIO: u32 = 38;
const RADIO_OFF: i32 = -9;
const NOT_UP: i32 = -4;
const BUSY: i32 = -16;
const GET_BSSID: u32 = 23;
// The primary AP accepts stations without a MAC list. Refuse requests
// for either allow-list or deny-list operation until those are modeled.
// https://android.googlesource.com/kernel/amlogic-tv-modules/dhd-driver/+/refs/tags/android-tv-10.0.0_r0.1/bcmdhd.100.10.315.x/include/wlioctl_defs.h#1042
const GET_MACMODE: u32 = 105;
const SET_MACMODE: u32 = 106;
const GET_VAR: u32 = 262;
const SET_VAR: u32 = 263;
const BAD_ARGUMENT: i32 = -2;
const TOO_SHORT: i32 = -14;
const NOT_ASSOCIATED: i32 = -17;
const UNSUPPORTED: i32 = -23;
const VER: &[u8] = b"FujiMod CYW43455 emulator\n\0";
const CAP: &[u8] = b"\0";

/// Read-only variables independent of regulatory downloads.
// This virtual profile has one receive chain and no HT/VHT operation.
// qtxpower uses quarter dBm. Zero is a model setting, not an RF measurement.
// https://android.googlesource.com/kernel/amlogic-tv-modules/dhd-driver/+/refs/tags/android-tv-10.0.0_r0.1/bcmdhd.100.10.315.x/wl_cfg80211.c#1661
fn variables(mac: &[u8; 6]) -> [(&[u8], &[u8]); 7] {
    const ZERO: &[u8] = &0u32.to_le_bytes();
    [
        (b"cur_etheraddr", mac),
        (b"ver", VER),
        (b"cap", CAP),
        (b"nmode", ZERO),
        (b"vhtmode", ZERO),
        (b"rxchain", &[1, 0, 0, 0]),
        (b"qtxpower", ZERO),
    ]
}

/// Runtime control state of one unassociated FullMAC instance.
#[derive(Default, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Firmware {
    #[serde(skip)]
    diagnostics: Diagnostics,
    regulatory: regulatory::Regulatory,
    #[serde(default)]
    events: events::EventMask,
    #[serde(default)]
    up: bool,
    #[serde(default)]
    software_disabled: bool,
    #[serde(default)]
    scan: Option<Scan>,
    #[serde(default)]
    dwell: Dwell,
    #[serde(default)]
    ap: ap::AccessPoint,
    #[serde(default)]
    radio: Radio,
    #[serde(default)]
    filter: filter::Filter,
    #[serde(default)]
    roaming: super::roam::Roaming,
    #[serde(default)]
    peer: crate::wire::management::association::Peer,
    keys: keys::Keys,
    // wl_scb_probe_t stores timeout, activity interval and probe limit as
    // three little-endian u32s. Keep the configured policy across DOWN.
    // This ideal link does not simulate lost MAC acknowledgments.
    // https://android.googlesource.com/kernel/amlogic-tv-modules/dhd-driver/+/refs/tags/android-tv-10.0.0_r0.1/bcmdhd.100.10.315.x/include/wlioctl.h#8310
    // https://android.googlesource.com/kernel/amlogic-tv-modules/dhd-driver/+/refs/tags/android-tv-10.0.0_r0.1/bcmdhd.100.10.315.x/wl_cfg80211.c#11482
    #[serde(default)]
    scb_probe: Option<[u8; 12]>,
    #[serde(default)]
    vendor: super::vendor::VendorIes,
}

pub(crate) struct AssociationReply {
    pub(crate) response: Option<Vec<u8>>,
    pub(crate) indication: Option<Vec<u8>>,
}

impl Firmware {
    pub(crate) fn restart(&mut self) {
        *self = Self {
            diagnostics: std::mem::take(&mut self.diagnostics),
            ..Self::default()
        };
    }

    pub(crate) fn diagnostics(&self) -> serde_json::Value {
        let mut report = self.diagnostics.report();
        // Current milestones, independent of counters that reset on restore.
        // Never serialize identifiers, key bytes or packet contents here.
        report["access_point"] = serde_json::json!({
            "requested": self.ap.active(),
            "online": self.radio.online(),
            "wpa2": self.protected(),
            "associated": self.peer.associated().is_some(),
            "pairwise_key_installed": self.installed_key(false).is_some(),
            "group_key_installed": self.installed_key(true).is_some(),
        });
        report
    }
    pub(crate) fn validate(&self, now_ms: u64, mac: [u8; 6]) -> Result<(), String> {
        self.dwell.validate()?;
        if let Some(scan) = self.scan {
            if !self.up || self.software_disabled {
                return Err("scan without an active radio".into());
            }
            scan.validate(now_ms)?;
        }
        self.ap
            .validate(self.up, self.software_disabled, self.scan.is_some())?;
        self.radio.validate(&self.ap, now_ms)?;
        self.filter.validate()?;
        self.vendor.validate()?;
        self.roaming.validate()?;
        if self.radio.online() {
            let ap = management(&self.ap, mac);
            match self.rsn()? {
                Some(profile) => self.peer.validate_with_rsn(&ap, profile)?,
                None => self.peer.validate(Some(&ap))?,
            }
        } else {
            self.peer.validate(None)?;
        }
        self.keys
            .validate(self.ap.active() && self.protected(), self.associated_peer())?;
        self.regulatory.validate()
    }

    pub(crate) fn next_poll_ms(&self) -> Option<u64> {
        self.scan
            .map(Scan::deadline)
            .into_iter()
            .chain(self.radio.deadline())
            .min()
    }

    pub(crate) fn poll(&mut self, now_ms: u64, mac: [u8; 6]) -> Result<Option<Vec<u8>>, String> {
        if let Some(event) = self.radio.advance(
            now_ms,
            mac,
            self.events.enabled(crate::wire::event::LINK),
            self.ap.active(),
        )? {
            return Ok(Some(event));
        }
        let Some(scan) = self.scan.filter(|s| s.deadline() <= now_ms) else {
            return Ok(None);
        };
        let frame = self
            .events
            .enabled(crate::wire::event::ESCAN_RESULT)
            .then(|| scan.completion(mac))
            .transpose()?;
        self.scan = None;
        Ok(frame)
    }

    /// A protected BSS still requires key establishment after association.
    pub(crate) fn protected(&self) -> bool {
        self.ap.security() == Some(ap::SecurityMode::Wpa2PskCcmp)
    }

    fn rsn(&self) -> Result<Option<Rsn>, String> {
        if self.radio.online() && self.ap.security().is_none() {
            return Err("active BSS has no complete security policy".into());
        }
        Ok(self.protected().then(Rsn::psk_ccmp))
    }

    pub(crate) fn next_beacon_ms(&self) -> Option<u64> {
        self.radio.next_beacon_ms(self.ap.beacon_period())
    }

    pub(crate) fn beacon(&mut self, mac: [u8; 6], now: u64) -> Result<Option<Vec<u8>>, String> {
        let mut frame = self
            .radio
            .beacon(&management(&self.ap, mac), now, self.rsn()?)?;
        if let Some(bytes) = &mut frame {
            self.vendor.append(1, bytes);
        }
        Ok(frame)
    }

    pub(crate) fn probe(
        &mut self,
        mac: [u8; 6],
        now: u64,
        channel: u8,
        bytes: &[u8],
    ) -> Result<Option<Vec<u8>>, String> {
        let ap = management(&self.ap, mac);
        if ap.channel != channel {
            return Ok(None);
        }
        let mut frame = self.radio.probe(&ap, now, bytes, self.rsn()?)?;
        if let Some(bytes) = &mut frame {
            self.vendor.append(2, bytes);
        }
        Ok(frame)
    }

    pub(crate) fn association(
        &mut self,
        mac: [u8; 6],
        channel: u8,
        request: &[u8],
        fifo_space: bool,
    ) -> Result<AssociationReply, String> {
        let ap = management(&self.ap, mac);
        let rsn = self.rsn()?;
        let mut indication = None;
        let mut response = self.radio.respond(|sequence| {
            // Commit the peer and sequence only when a subscribed event can
            // be queued. Retries still get a response without another join.
            let mut next = self.peer.clone();
            let reply = match rsn {
                Some(profile) => next.respond_with_rsn(&ap, channel, request, sequence, profile)?,
                None => next.respond(&ap, channel, request, sequence)?,
            };
            if let Some(message) = super::radio::indication(mac, &self.peer, &next, request)?
                && self.events.enabled(message.event_type)
            {
                if !fifo_space {
                    return Err("peer indication needs host FIFO space".into());
                }
                let mut bytes = vec![0; crate::wire::event::OVERHEAD + message.data.len()];
                crate::wire::event::encode(&message, &mut bytes)?;
                indication = Some(bytes);
            }
            if self.peer.associated() != next.associated() {
                self.keys.forget_peer();
            }
            self.peer = next;
            Ok(reply)
        })?;
        if let Some(bytes) = &mut response {
            match bytes.first() {
                Some(0x10) => self.vendor.append(4, bytes),
                Some(0xb0) => self.vendor.append(8, bytes),
                _ => {}
            }
        }
        Ok(AssociationReply {
            response,
            indication,
        })
    }

    pub(crate) fn associated_peer(&self) -> Option<[u8; 6]> {
        self.peer.associated()
    }

    pub(crate) fn take_keys_changed(&mut self) -> bool {
        std::mem::take(&mut self.keys.changed)
    }

    pub(crate) fn installed_key(&self, group: bool) -> Option<&keys::Key> {
        if group {
            self.keys.group.as_ref()
        } else {
            self.keys.pairwise.as_ref()
        }
    }

    pub(crate) fn tx_key(&mut self, group: bool) -> Option<&mut keys::Key> {
        if group {
            self.keys.group.as_mut()
        } else {
            self.keys.pairwise.as_mut()
        }
    }

    pub(crate) fn rx_key(&mut self) -> Option<&mut keys::Key> {
        self.tx_key(false)
    }

    pub(crate) fn transmit(
        &mut self,
        mac: [u8; 6],
        peer: [u8; 6],
        ethernet: &[u8],
    ) -> Result<Option<Vec<u8>>, String> {
        self.radio
            .respond(|seq| crate::wire::data::from_ap(mac, peer, ethernet, seq).map(Some))
    }

    pub(crate) fn on_channel(&self, channel: u8) -> bool {
        self.radio.online() && channel == self.ap.chanspec() as u8
    }

    pub(crate) fn accepts(&self, mac: [u8; 6], ethernet: &[u8]) -> bool {
        self.filter.accepts(mac, ethernet)
    }

    /// Produce one BCDC response without transport framing. Unsupported commands
    /// and iovars complete with a negative BCME status. Malformed frames do not
    /// consume a request or generate an acknowledgment.
    pub fn reply(&mut self, payload: &[u8], mac: [u8; 6], now_ms: u64) -> Result<Vec<u8>, String> {
        check_mac(mac)?;
        let request = Request::parse(payload, Framing::Dhd)?;
        let response = self.respond(&request, mac, now_ms)?;
        self.radio.update(self.ap.active(), now_ms);
        if !self.radio.online() {
            self.peer = Default::default();
            self.keys.forget_peer();
        }
        if !self.ap.active() {
            self.keys.forget_group();
        }
        let name = if matches!(request.command, GET_VAR | SET_VAR) {
            request.name().ok()
        } else {
            None
        };
        self.diagnostics.record(
            now_ms,
            Exchange {
                command: request.command,
                set: request.flags & SET != 0,
                name,
                input_len: request.input.len(),
                capacity: request.output_len,
                status: word(&response, 12) as i32,
            },
        );
        Ok(response)
    }

    fn respond(
        &mut self,
        request: &Request<'_>,
        mac: [u8; 6],
        now_ms: u64,
    ) -> Result<Vec<u8>, String> {
        if let Some(reply) = self
            .roaming
            .handle(request)
            .or_else(|| self.dwell.handle(request))
        {
            return reply;
        }
        if let Some(result) = self.ap.handle(
            request,
            self.up,
            self.software_disabled,
            self.scan.is_some(),
        ) {
            // In APSTA mode the primary AP can start directly from DOWN.
            // Commit the power transition only after a valid nonempty SSID.
            // X-E5 1.12 issued DOWN, apsta, SET_AP and SET_SSID with no UP
            // between them. Standalone AP mode still requires explicit UP.
            if self.ap.active() {
                self.up = true;
            }
            return result;
        }
        let set = request.flags & SET != 0;
        let promisc = self.filter.promisc();
        let country = self.regulatory.country();
        let status = self.regulatory.clmload_status().to_le_bytes();
        let up = u32::from(self.up).to_le_bytes();
        let radio = u32::from(self.software_disabled).to_le_bytes();
        let mask;
        let answer: &[u8] = match request.command {
            0
            | 1
            | GET_RADIO
            | GET_UP
            | filter::GET_PROMISC
            | GET_INFRA
            | GET_MACMODE
            | bands::GET_BANDLIST
            | bands::GET_BAND
            | bands::GET_VALID_CHANNELS
            | GET_BSSID
            | revision::COMMAND
            | GET_VAR
                if set =>
            {
                return Err("unexpected BCDC set flag".into());
            }
            0 => MAGIC,
            1 => VERSION,
            GET_UP => &up,
            GET_RADIO => &radio,
            SET_RADIO => {
                if !set {
                    return Err("missing BCDC radio set flag".into());
                }
                let [disable @ (0 | 1), 0, 1, 0] = request.input else {
                    return Ok(request.encode(BAD_ARGUMENT, 0, &[]));
                };
                self.software_disabled = *disable != 0;
                if self.software_disabled {
                    self.ap.stop();
                    self.scan = None;
                }
                return Ok(request.encode(0, 0, &[]));
            }
            filter::GET_PROMISC => &promisc,
            filter::SET_PROMISC => {
                if !set {
                    return Err("missing BCDC promiscuous mode set flag".into());
                }
                let status = if self.filter.set_promisc(request.input).is_ok() {
                    0
                } else {
                    BAD_ARGUMENT
                };
                return Ok(request.encode(status, 0, &[]));
            }
            GET_MACMODE => &[0; 4],
            SET_MACMODE => {
                if !set {
                    return Err("missing BCDC MAC mode set flag".into());
                }
                let status = match request.input {
                    [0, 0, 0, 0] => 0,
                    [_, _, _, _] => UNSUPPORTED,
                    _ => BAD_ARGUMENT,
                };
                return Ok(request.encode(status, 0, &[]));
            }
            GET_INFRA => INFRA,
            SET_INFRA => {
                if !set {
                    return Err("missing BCDC infrastructure set flag".into());
                }
                let status = if request.input == INFRA {
                    0
                } else if request.input.len() != 4 {
                    BAD_ARGUMENT
                } else {
                    UNSUPPORTED
                };
                return Ok(request.encode(status, 0, &[]));
            }
            bands::GET_BANDLIST | bands::GET_BAND | bands::GET_VALID_CHANNELS => {
                let Ok(value) = bands::command(request.command, request.input) else {
                    return Ok(request.encode(BAD_ARGUMENT, 0, &[]));
                };
                value
            }
            UP | DOWN => {
                if !set {
                    return Err("missing BCDC interface set flag".into());
                }
                if !matches!(request.input, [] | [0 | 1, 0, 0, 0]) {
                    return Ok(request.encode(BAD_ARGUMENT, 0, &[]));
                }
                self.up = request.command == UP;
                if !self.up {
                    self.ap.stop();
                    self.scan = None;
                }
                return Ok(request.encode(0, 0, &[]));
            }
            GET_BSSID if self.radio.online() => &mac,
            GET_BSSID => return Ok(request.encode(NOT_ASSOCIATED, 0, &[])),
            revision::COMMAND => {
                let Some(size) = revision::length(request.output_len) else {
                    return Ok(request.encode(TOO_SHORT, revision::LEGACY, &[]));
                };
                return Ok(request.encode(0, size, &revision::data()[..size]));
            }
            GET_VAR => {
                let name = request.name()?;
                match name {
                    b"scb_probe" => match self.scb_probe.as_ref() {
                        Some(policy) => policy,
                        None => return Ok(request.encode(UNSUPPORTED, 0, &[])),
                    },
                    b"bss" => {
                        // wl_cfg80211_bss_isup sends a zero-based index in a
                        // shared get buffer. Its spare capacity is not input.
                        let input = &request.input[name.len() + 1..];
                        if input.len() < 4 {
                            return Ok(request.encode(BAD_ARGUMENT, 0, &[]));
                        }
                        if word(input, 0) != 0 {
                            return Ok(request.encode(UNSUPPORTED, 0, &[]));
                        }
                        if self.radio.online() {
                            &[1, 0, 0, 0]
                        } else {
                            &[0; 4]
                        }
                    }
                    b"allmulti" | b"mcast_list" => {
                        let Ok(reply) = self.filter.get(name, &request.input[name.len() + 1..])
                        else {
                            return Ok(request.encode(BAD_ARGUMENT, 0, &[]));
                        };
                        mask = reply;
                        &mask
                    }
                    b"event_msgs" | b"event_msgs_ext" => {
                        let Ok(reply) = self.events.get(name, &request.input[name.len() + 1..])
                        else {
                            return Ok(request.encode(BAD_ARGUMENT, 0, &[]));
                        };
                        mask = reply;
                        &mask
                    }
                    b"chanspecs" | b"per_chan_info" => {
                        let Ok(value) = bands::get(name, &request.input[name.len() + 1..]) else {
                            return Ok(request.encode(BAD_ARGUMENT, 0, &[]));
                        };
                        value
                    }
                    b"country" => &country,
                    b"clmload_status" => &status,
                    _ => {
                        let Some((_, value)) =
                            variables(&mac).into_iter().find(|(key, _)| *key == name)
                        else {
                            return Ok(request.encode(UNSUPPORTED, 0, &[]));
                        };
                        value
                    }
                }
            }
            SET_VAR => {
                if !set {
                    return Err("missing BCDC set flag".into());
                }
                let name = request.name()?;
                let input = &request.input[name.len() + 1..];
                let result = match name {
                    b"vndr_ie" => self.vendor.set(input),
                    b"scb_probe" => {
                        let Ok(policy) = input.try_into() else {
                            return Ok(request.encode(BAD_ARGUMENT, 0, &[]));
                        };
                        self.scb_probe = Some(policy);
                        return Ok(request.encode(0, 0, &[]));
                    }
                    b"bss" => return Ok(request.encode(self.ap.set_bss(input, mac), 0, &[])),
                    b"allmulti" | b"mcast_list" => self.filter.set(name, input),
                    b"event_msgs" | b"event_msgs_ext" => self.events.set(name, input),
                    b"escan" => {
                        if !self.up {
                            return Ok(request.encode(NOT_UP, 0, &[]));
                        }
                        if self.software_disabled {
                            return Ok(request.encode(RADIO_OFF, 0, &[]));
                        }
                        if self.scan.is_some() || self.ap.active() {
                            return Ok(request.encode(BUSY, 0, &[]));
                        }
                        Scan::start(input, now_ms, &self.dwell).map(|scan| self.scan = Some(scan))
                    }
                    b"wsec_key" | b"bsscfg:wsec_key" => {
                        if !self.protected() {
                            return Ok(request.encode(UNSUPPORTED, 0, &[]));
                        }
                        if !self.ap.active() {
                            return Ok(request.encode(NOT_UP, 0, &[]));
                        }
                        let key = if name == b"wsec_key" {
                            input
                        } else if let Some(key) = input.strip_prefix(&[0; 4]) {
                            key
                        } else {
                            return Ok(request.encode(BAD_ARGUMENT, 0, &[]));
                        };
                        self.keys.set(key, self.associated_peer())
                    }
                    b"clmload" => self.regulatory.clmload(input),
                    _ => return Ok(request.encode(UNSUPPORTED, 0, &[])),
                };
                let status = if result.is_ok() { 0 } else { BAD_ARGUMENT };
                return Ok(request.encode(status, 0, &[]));
            }
            _ => return Ok(request.encode(UNSUPPORTED, 0, &[])),
        };
        if request.output_len < answer.len() {
            return Ok(request.encode(TOO_SHORT, answer.len(), &[]));
        }
        Ok(request.encode(0, answer.len(), answer))
    }
}

fn management(ap: &ap::AccessPoint, mac: [u8; 6]) -> crate::wire::management::Ap<'_> {
    crate::wire::management::Ap {
        bssid: mac,
        ssid: ap.ssid(),
        hidden: ap.hidden(),
        channel: ap.chanspec() as u8,
        interval_tu: ap.beacon_period(),
        dtim_period: ap.dtim_period(),
    }
}

/// Accept only response shapes this profile can emit. Request IDs may wrap.
/// A GET_VAR response contains the value alone, without the original name.
pub fn validate_unassociated_reply(payload: &[u8], mac: [u8; 6]) -> Result<(), String> {
    check_mac(mac)?;
    if payload.len() < HEADER {
        return Err("short saved BCDC response".into());
    }
    let command = word(payload, 0);
    let length = word(payload, 4) as usize;
    let flags = word(payload, 8) & !ID_MASK;
    let status = word(payload, 12) as i32;
    let data = &payload[HEADER..];
    if let Some(valid) = super::roam::valid_reply(command, flags, status, length, data) {
        return valid
            .then_some(())
            .ok_or_else(|| "invalid saved roaming control response".into());
    }
    if let Some(valid) = Dwell::valid_reply(command, flags, status, length, data) {
        return valid
            .then_some(())
            .ok_or_else(|| "invalid saved scan dwell response".into());
    }
    if let Some(valid) = ap::valid_reply(command, flags, status, length, data) {
        return valid
            .then_some(())
            .ok_or_else(|| "invalid saved AP control response".into());
    }
    let matches_value = |value: &[u8]| {
        length == value.len()
            && match (flags, status) {
                (0, 0) => data == value,
                (1, TOO_SHORT) => data.is_empty(),
                _ => false,
            }
    };
    let empty = |bits, code| flags == bits && status == code && length == 0 && data.is_empty();
    let band_reply = || match (flags, status) {
        (0, 0) if length == data.len() => bands::valid_reply(command, length, Some(data)),
        (1, TOO_SHORT) if data.is_empty() => bands::valid_reply(command, length, None),
        _ => false,
    };
    let valid = match command {
        0 => matches_value(MAGIC),
        1 => matches_value(VERSION),
        GET_UP | GET_RADIO | filter::GET_PROMISC => {
            matches_value(&0u32.to_le_bytes()) || matches_value(&1u32.to_le_bytes())
        }
        UP | DOWN | SET_RADIO | filter::SET_PROMISC => {
            empty(SET, 0) || empty(1 | SET, BAD_ARGUMENT)
        }
        GET_MACMODE => matches_value(&[0; 4]),
        GET_INFRA => matches_value(INFRA),
        SET_INFRA | SET_MACMODE => {
            empty(SET, 0) || empty(1 | SET, UNSUPPORTED) || empty(1 | SET, BAD_ARGUMENT)
        }
        bands::GET_BANDLIST | bands::GET_BAND | bands::GET_VALID_CHANNELS => {
            empty(1, BAD_ARGUMENT) || band_reply()
        }
        GET_BSSID => empty(1, NOT_ASSOCIATED) || matches_value(&mac),
        revision::COMMAND => {
            (length == revision::LEGACY || status == 0)
                && revision::length(length)
                    .is_some_and(|size| matches_value(&revision::data()[..size]))
        }
        GET_VAR => {
            empty(1, UNSUPPORTED)
                || band_reply()
                || empty(1, BAD_ARGUMENT)
                || match (flags, status) {
                    (0, 0) if length == data.len() => {
                        length == 12
                            || events::valid_reply(length, Some(data))
                            || filter::valid_reply(length, Some(data))
                    }
                    (1, TOO_SHORT) if data.is_empty() => {
                        length == 12
                            || events::valid_reply(length, None)
                            || filter::valid_reply(length, None)
                    }
                    _ => false,
                }
                || matches_value(&regulatory::NULL_COUNTRY)
                || matches_value(&regulatory::WORLD_COUNTRY)
                || matches_value(&0i32.to_le_bytes())
                || matches_value(&8i32.to_le_bytes())
                || variables(&mac)
                    .iter()
                    .any(|(_, value)| matches_value(value))
        }
        SET_VAR => {
            empty(1 | SET, RADIO_OFF)
                || empty(1 | SET, NOT_UP)
                || empty(1 | SET, BUSY)
                || empty(SET, 0)
                || empty(1 | SET, BAD_ARGUMENT)
                || empty(1 | SET, UNSUPPORTED)
        }
        _ => empty(1, UNSUPPORTED) || empty(1 | SET, UNSUPPORTED),
    };
    if !valid {
        return Err("invalid saved unassociated BCDC response".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAC: [u8; 6] = [2, 0, 0, 0, 0, 1];
    const PEER: [u8; 6] = [2, 0, 0, 0, 0, 2];
    const IES: &[u8] = &[0, 1, b'a', 1, 4, 2, 4, 11, 22];

    fn start(protected: bool) -> Firmware {
        let mut firmware = Firmware::default();
        let mut set = |cmd: u32, input: &[u8]| {
            let mut payload = Vec::new();
            for word in [cmd, input.len() as u32, SET, 0] {
                payload.extend(word.to_le_bytes());
            }
            payload.extend(input);
            let response = firmware.reply(&payload, MAC, 0).unwrap();
            assert_eq!(word(&response, 12), 0, "command {cmd}");
        };
        set(118, &1u32.to_le_bytes());
        set(22, &[0; 4]);
        set(134, &[if protected { 4 } else { 0 }, 0, 0, 0]);
        set(165, &[if protected { 0x80 } else { 0 }, 0, 0, 0]);
        set(UP, &1u32.to_le_bytes());
        let mut ssid = [0; 36];
        ssid[..5].copy_from_slice(&[1, 0, 0, 0, b'a']);
        set(26, &ssid);
        firmware.poll(1, MAC).unwrap();
        firmware.validate(1, MAC).unwrap();
        assert_eq!(firmware.protected(), protected);
        firmware
    }

    fn request(kind: u8, body: &[u8]) -> Vec<u8> {
        let mut frame = vec![kind, 0, 0, 0];
        frame.extend(MAC);
        frame.extend(PEER);
        frame.extend(MAC);
        frame.extend([0, 0]);
        frame.extend(body);
        frame
    }

    #[test]
    fn primary_bss_advertisement_association_and_checkpoint_share_one_security_policy() {
        for protected in [false, true] {
            let mut firmware = start(protected);
            let rsn = Rsn::psk_ccmp().encode();
            let beacon = firmware.beacon(MAC, 1).unwrap().unwrap();
            let probe = firmware
                .probe(MAC, 1, 1, &request(0x40, IES))
                .unwrap()
                .unwrap();
            for frame in [beacon, probe] {
                assert_eq!(frame[34] & 0x10 != 0, protected);
                assert_eq!(frame.ends_with(&rsn), protected);
            }
            let auth = request(0xb0, &[0, 0, 1, 0, 0, 0]);
            firmware.association(MAC, 1, &auth, true).unwrap();
            let mut join = request(0, &[if protected { 17 } else { 1 }, 0, 10, 0]);
            join.extend(IES);
            if protected {
                let rejected = firmware.association(MAC, 1, &join, true).unwrap();
                assert_eq!(rejected.response.unwrap()[26], 40);
                assert!(firmware.associated_peer().is_none());
                join.extend(&rsn);
            }
            let accepted = firmware.association(MAC, 1, &join, true).unwrap();
            assert_eq!(accepted.response.unwrap()[26], 0);
            assert_eq!(firmware.associated_peer(), Some(PEER));
            let saved = serde_json::to_value(&firmware).unwrap();
            let restored: Firmware = serde_json::from_value(saved).unwrap();
            restored.validate(1, MAC).unwrap();
            let mut other = start(!protected);
            other.peer = restored.peer;
            assert!(other.validate(1, MAC).is_err());
        }
    }

    fn key_record(group: bool) -> [u8; 164] {
        let mut bytes = [0; 164];
        bytes[0] = u8::from(group);
        bytes[4] = 16;
        bytes[8..24].fill(if group { 51 } else { 47 });
        bytes[112] = 4;
        if group {
            bytes[116] = 2;
        } else {
            bytes[156..162].copy_from_slice(&PEER);
        }
        bytes
    }

    fn control(firmware: &mut Firmware, cmd: u32, data: &[u8], status: i32) {
        let mut payload = Vec::new();
        for word in [
            cmd,
            data.len() as u32,
            if cmd == GET_VAR { 0 } else { SET },
            0,
        ] {
            payload.extend(word.to_le_bytes());
        }
        payload.extend(data);
        let reply = firmware.reply(&payload, MAC, 1).unwrap();
        assert_eq!(reply.len(), HEADER);
        assert_eq!(word(&reply, 12) as i32, status);
        validate_unassociated_reply(&reply, MAC).unwrap();
    }

    #[test]
    fn station_probe_policy_is_atomic_and_readable() {
        let mut fw = start(true);
        let mut data = b"scb_probe\0".to_vec();
        for value in [60u32, 10, 3] {
            data.extend(value.to_le_bytes());
        }
        control(&mut fw, SET_VAR, &data, 0);
        control(&mut fw, SET_VAR, &data[..21], BAD_ARGUMENT);
        let mut request = Vec::new();
        for word in [GET_VAR, 12, 0, 0] {
            request.extend(word.to_le_bytes());
        }
        request.extend(b"scb_probe\0\0\0");
        let reply = fw.reply(&request, MAC, 1).unwrap();
        validate_unassociated_reply(&reply, MAC).unwrap();
        assert_eq!(&reply[HEADER..], &data[10..]);
    }

    #[test]
    fn primary_apsta_brings_up_only_a_valid_bss() {
        let mut fw = Firmware::default();
        control(&mut fw, DOWN, &[0; 4], 0);
        control(&mut fw, SET_VAR, b"apsta\0\x01\0\0\0", 0);
        control(&mut fw, 118, &[1, 0, 0, 0], 0);
        let mut ssid = [0; 36];
        ssid[..5].copy_from_slice(&[1, 0, 0, 0, b'a']);
        control(&mut fw, 26, &ssid, UNSUPPORTED);
        assert!(!fw.up);
        for (cmd, value) in [(22, 0), (134, 4), (165, 0x80)] {
            control(&mut fw, cmd, &[value, 0, 0, 0], 0);
        }
        control(&mut fw, 26, &[0; 36], 0);
        assert!(!fw.up);
        control(&mut fw, 26, &ssid, 0);
        assert!(fw.up && fw.ap.active() && fw.protected());
        fw.validate(1, MAC).unwrap();
        fw.poll(2, MAC).unwrap();
        assert!(fw.radio.online());
    }

    #[test]
    fn dhd_primary_role_change_and_bss_lifetime() {
        let mut fw = Firmware::default();
        let read = |fw: &mut Firmware, cmd: u32, data: &[u8]| {
            let mut payload = Vec::new();
            for value in [cmd, data.len() as u32, 0, 0] {
                payload.extend(value.to_le_bytes());
            }
            payload.extend(data);
            let reply = fw.reply(&payload, MAC, 1).unwrap();
            validate_unassociated_reply(&reply, MAC).unwrap();
            word(&reply, HEADER)
        };
        let mut role = [0; 20];
        role[..4].copy_from_slice(b"bss\0");
        role[8] = 2;
        let query = &role[..8];
        control(&mut fw, UP, &[1, 0, 0, 0], 0);
        control(&mut fw, SET_VAR, &role, 0);
        assert_eq!(read(&mut fw, 117, &[0; 4]), 1);
        assert_eq!(read(&mut fw, GET_VAR, query), 0);
        assert!(!fw.ap.active());
        control(&mut fw, SET_VAR, &role[..12], UNSUPPORTED);
        control(&mut fw, SET_VAR, &role[..19], BAD_ARGUMENT);
        let mut other = role;
        other[4] = 1;
        control(&mut fw, SET_VAR, &other, UNSUPPORTED);
        other = role;
        other[12..18].copy_from_slice(&PEER);
        control(&mut fw, SET_VAR, &other, UNSUPPORTED);
        for (cmd, value) in [(22, 0), (134, 4), (165, 0x80)] {
            control(&mut fw, cmd, &[value, 0, 0, 0], 0);
        }
        let mut ssid = [0; 36];
        ssid[..5].copy_from_slice(&[1, 0, 0, 0, b'a']);
        control(&mut fw, 26, &ssid, 0);
        assert_eq!(read(&mut fw, GET_VAR, query), 0);
        fw.poll(2, MAC).unwrap();
        assert_eq!(read(&mut fw, GET_VAR, query), 1);
        assert!(fw.protected());
        let mut down = [0; 12];
        down[..4].copy_from_slice(b"bss\0");
        control(&mut fw, SET_VAR, &down, 0);
        assert_eq!(read(&mut fw, GET_VAR, query), 0);
        assert!(fw.ap.role());
        role[8] = 3;
        control(&mut fw, SET_VAR, &role, 0);
        assert_eq!(read(&mut fw, 117, &[0; 4]), 0);
    }

    fn install(firmware: &mut Firmware, data: &[u8], status: i32) {
        control(
            firmware,
            SET_VAR,
            &[&b"wsec_key\0"[..], data].concat(),
            status,
        );
    }

    #[test]
    fn key_lifetimes_reinstallation_and_checkpoint() {
        let mut firmware = start(true);
        let mut pair = key_record(false);
        let group = key_record(true);
        install(&mut start(false), &group, UNSUPPORTED);
        install(&mut firmware, &pair, BAD_ARGUMENT);
        install(&mut firmware, &group, 0);
        assert!(firmware.take_keys_changed());
        let auth = request(0xb0, &[0, 0, 1, 0, 0, 0]);
        firmware.association(MAC, 1, &auth, true).unwrap();
        let mut join = request(0, &[17, 0, 10, 0]);
        join.extend(IES);
        join.extend(Rsn::psk_ccmp().encode());
        firmware.association(MAC, 1, &join, true).unwrap();
        pair[132] = 1;
        pair[140] = 1;
        pair[144] = 5;
        install(&mut firmware, &pair, 0);
        assert!(firmware.take_keys_changed());
        assert_eq!(firmware.rx_key().unwrap().rx_pn, 65541);
        firmware.tx_key(false).unwrap().tx_pn = 45;
        pair[144] = 0;
        install(&mut firmware, &pair, 0);
        assert!(!firmware.take_keys_changed());
        control(&mut firmware, GET_VAR, b"wsec_key\0", UNSUPPORTED);
        for (offset, value) in [
            (0, 1),
            (4, 32),
            (112, 2),
            (116, 2),
            (132, 2),
            (156, 4),
            (8, 51),
        ] {
            let mut bad = pair;
            bad[offset] = value;
            if offset == 8 {
                bad[8..24].fill(51);
            }
            install(&mut firmware, &bad, BAD_ARGUMENT);
        }
        install(&mut firmware, &pair[..163], BAD_ARGUMENT);
        assert!(!firmware.take_keys_changed());
        let snapshot = serde_json::to_value(&firmware).unwrap();
        let mut restored: Firmware = serde_json::from_value(snapshot).unwrap();
        restored.validate(1, MAC).unwrap();
        let key = restored.installed_key(false).unwrap();
        assert_eq!((key.rx_pn, key.tx_pn), (65541, 45));
        restored.tx_key(false).unwrap().tx_pn = 1 << 48;
        assert!(restored.validate(1, MAC).is_err());
        restored.tx_key(false).unwrap().tx_pn = 45;
        restored.peer = Default::default();
        assert!(restored.validate(1, MAC).is_err());
        firmware
            .association(MAC, 1, &request(0xc0, &[3, 0]), true)
            .unwrap();
        assert!(firmware.take_keys_changed());
        assert!(firmware.rx_key().is_none());
        assert!(firmware.installed_key(true).is_some());
        control(&mut firmware, 26, &[0; 36], 0);
        assert!(firmware.take_keys_changed());
        assert!(firmware.installed_key(true).is_none());
    }

    #[test]
    fn group_key_interface_index_rotation_and_deletion() {
        let mut firmware = start(true);
        let mut key = key_record(true);
        for interface in [1u32, 0] {
            let input = [&b"bsscfg:wsec_key\0"[..], &interface.to_le_bytes(), &key].concat();
            control(
                &mut firmware,
                SET_VAR,
                &input,
                if interface == 0 { 0 } else { BAD_ARGUMENT },
            );
            assert_eq!(firmware.take_keys_changed(), interface == 0);
        }
        firmware.tx_key(true).unwrap().tx_pn = 22;
        key[0] = 2;
        install(&mut firmware, &key, 0);
        assert!(firmware.take_keys_changed());
        assert_eq!(firmware.installed_key(true).unwrap().tx_pn, 22);
        key[8] += 1;
        install(&mut firmware, &key, 0);
        assert!(firmware.take_keys_changed());
        assert_eq!(firmware.installed_key(true).unwrap().tx_pn, 0);
        let mut delete = [0; 164];
        delete[116] = 2;
        for index in [1, 2] {
            delete[0] = index;
            install(&mut firmware, &delete, 0);
            assert_eq!(firmware.take_keys_changed(), index == 2);
        }
        assert!(firmware.installed_key(true).is_none());
    }
}
