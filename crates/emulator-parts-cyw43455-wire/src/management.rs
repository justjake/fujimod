//! Legacy infrastructure management MPDUs, without PHY headers or FCS.
//! Open by default. Advertising an RSN profile does not establish a key.
//! The virtual primary AP uses its interface MAC as BSSID, one 20 MHz channel
//! in 1–11, basic DSSS rates and optional ERP rates. No buffered traffic,
//! power-save queues, multiple BSSIDs, HT operation or airtime simulation.
//!
//! Linux v6.18 frame control, address layout, fixed fields and element IDs:
//! <https://github.com/torvalds/linux/blob/v6.18/include/linux/ieee80211.h#L69-L71>
//! <https://github.com/torvalds/linux/blob/v6.18/include/linux/ieee80211.h#L1407-L1473>
//! <https://github.com/torvalds/linux/blob/v6.18/include/linux/ieee80211.h#L3667-L3702>
//! IEEE Std 802.11-2020 §9.4.2.5 TIM layout and Linux empty bitmap:
//! <https://github.com/torvalds/linux/blob/v6.18/include/linux/ieee80211.h#L942-L963>
//! <https://github.com/torvalds/linux/blob/v6.18/net/mac80211/tx.c#L5012-L5050>
//! Zero-length SSID hiding:
//! <https://github.com/torvalds/linux/blob/v6.18/include/uapi/linux/nl80211.h#L6317-L6329>
//! Privacy capability and ERP, Extended Supported Rates, RSN order:
//! <https://github.com/torvalds/linux/blob/v6.18/include/linux/ieee80211.h#L3210-L3223>
//! <https://android.googlesource.com/platform/external/wpa_supplicant_8/+/refs/tags/android-14.0.0_r1/src/ap/beacon.c#653>
//! <https://android.googlesource.com/platform/external/wpa_supplicant_8/+/refs/tags/android-14.0.0_r1/src/ap/beacon.c#1765>

use super::rsn::Rsn;

pub mod association;

const RATES: &[u8] = &[1, 8, 0x82, 0x84, 0x8b, 0x96, 12, 18, 24, 36];
const EXT_RATES: &[u8] = &[50, 4, 48, 72, 96, 108];
const BROADCAST: [u8; 6] = [0xff; 6];

/// The SSID is a nonempty octet string, even when hidden in beacons.
#[derive(Clone, Copy)]
pub struct Ap<'a> {
    pub bssid: [u8; 6],
    pub ssid: &'a [u8],
    pub hidden: bool,
    pub channel: u8,
    /// One time unit is 1024 microseconds.
    pub interval_tu: u16,
    /// Number of beacon intervals between DTIMs.
    pub dtim_period: u8,
}

fn unicast(mac: &[u8; 6]) -> bool {
    mac[0] & 1 == 0 && *mac != [0; 6]
}

impl Ap<'_> {
    fn validate(&self, sequence: u16) -> Result<(), String> {
        if !unicast(&self.bssid)
            || !(1..=32).contains(&self.ssid.len())
            || !(1..=11).contains(&self.channel)
            || self.interval_tu == 0
            || self.dtim_period == 0
            || sequence > 0xfff
        {
            return Err("invalid primary AP configuration or sequence number".into());
        }
        Ok(())
    }

    /// The caller supplies the TSF at transmission and 12-bit sequence number.
    /// A count of zero announces a DTIM. Countdown belongs to the AP clock.
    pub fn beacon(&self, tsf_us: u64, sequence: u16, dtim_count: u8) -> Result<Vec<u8>, String> {
        self.validate(sequence)?;
        if dtim_count >= self.dtim_period {
            return Err("DTIM count must be less than its period".into());
        }
        Ok(self.frame(BROADCAST, tsf_us, sequence, Some(dtim_count)))
    }

    /// Advertise the supplied WPA2-Personal CCMP profile, including when
    /// the SSID is hidden. No key material is included in the beacon.
    pub fn beacon_with_rsn(
        &self,
        tsf_us: u64,
        sequence: u16,
        dtim_count: u8,
        rsn: Rsn,
    ) -> Result<Vec<u8>, String> {
        Ok(advertise_rsn(
            self.beacon(tsf_us, sequence, dtim_count)?,
            rsn,
        ))
    }

    /// Accept an unfragmented probe on this channel. Ignore requests for a
    /// different AP and wildcard probes to a hidden network. A matching
    /// request receives the actual SSID, even when its beacon hides it.
    pub fn probe_response(
        &self,
        request: &[u8],
        tsf_us: u64,
        sequence: u16,
    ) -> Result<Option<Vec<u8>>, String> {
        self.validate(sequence)?;
        let probe = Probe::parse(request)?;
        if ![BROADCAST, self.bssid].contains(&probe.destination)
            || ![BROADCAST, self.bssid].contains(&probe.bssid)
            || probe.source == self.bssid
            || probe.channel.is_some_and(|channel| channel != self.channel)
            || !(probe.ssid == self.ssid || (probe.ssid.is_empty() && !self.hidden))
        {
            return Ok(None);
        }
        Ok(Some(self.frame(probe.source, tsf_us, sequence, None)))
    }

    /// Apply the same matching policy as the open probe path and advertise
    /// the AP's WPA2-Personal CCMP profile on every matching response.
    pub fn probe_response_with_rsn(
        &self,
        request: &[u8],
        tsf_us: u64,
        sequence: u16,
        rsn: Rsn,
    ) -> Result<Option<Vec<u8>>, String> {
        Ok(self
            .probe_response(request, tsf_us, sequence)?
            .map(|frame| advertise_rsn(frame, rsn)))
    }

    fn frame(&self, destination: [u8; 6], tsf_us: u64, sequence: u16, dtim: Option<u8>) -> Vec<u8> {
        let mut frame = Vec::with_capacity(96);
        let beacon = dtim.is_some();
        frame.extend_from_slice(&[if beacon { 0x80 } else { 0x50 }, 0, 0, 0]);
        frame.extend_from_slice(&destination);
        frame.extend_from_slice(&self.bssid);
        frame.extend_from_slice(&self.bssid);
        frame.extend_from_slice(&(sequence << 4).to_le_bytes());
        frame.extend_from_slice(&tsf_us.to_le_bytes());
        frame.extend_from_slice(&self.interval_tu.to_le_bytes());
        frame.extend_from_slice(&1u16.to_le_bytes()); // ESS, open
        let ssid = if beacon && self.hidden {
            &[]
        } else {
            self.ssid
        };
        frame.extend_from_slice(&[0, ssid.len() as u8]);
        frame.extend_from_slice(ssid);
        frame.extend_from_slice(RATES);
        frame.extend_from_slice(&[3, 1, self.channel]);
        if let Some(count) = dtim {
            frame.extend_from_slice(&[5, 4, count, self.dtim_period, 0, 0]);
        }
        frame.extend_from_slice(&[42, 1, 0]); // ERP information
        frame.extend_from_slice(EXT_RATES);
        frame
    }
}

// Both frame types have the same 24-byte header, 8-byte timestamp and
// 2-byte interval before the little-endian Capability Information field.
// In this legacy profile Extended Supported Rates is the last open IE.
fn advertise_rsn(mut frame: Vec<u8>, rsn: Rsn) -> Vec<u8> {
    frame[34] |= 1 << 4; // Privacy
    frame.extend(rsn.encode());
    frame
}

struct Probe<'a> {
    destination: [u8; 6],
    source: [u8; 6],
    bssid: [u8; 6],
    ssid: &'a [u8],
    channel: Option<u8>,
}

impl<'a> Probe<'a> {
    fn parse(frame: &'a [u8]) -> Result<Self, String> {
        let (header, mut ies) = frame.split_at_checked(24).ok_or("short probe header")?;
        // Allow retry and power management, but no HT control or fragmentation.
        let source = header[10..16].try_into().unwrap();
        if header[0] != 0x40 || header[1] & !0x18 != 0 || header[22] & 15 != 0 || !unicast(&source)
        {
            return Err("invalid legacy probe request header".into());
        }
        let mut ssid = None;
        let mut rates = false;
        let mut channel = None;
        while !ies.is_empty() {
            let [id, len, rest @ ..] = ies else {
                return Err("short probe element header".into());
            };
            let (value, remaining) = rest
                .split_at_checked(usize::from(*len))
                .ok_or("truncated probe element")?;
            match *id {
                0 if ssid.is_none() && value.len() <= 32 => ssid = Some(value),
                1 if !rates && (1..=8).contains(&value.len()) => rates = true,
                3 if channel.is_none() && value.len() == 1 => channel = Some(value[0]),
                0 | 1 | 3 => return Err("invalid or duplicate probe element".into()),
                _ => (),
            }
            ies = remaining;
        }
        if !rates {
            return Err("missing probe supported rates".into());
        }
        Ok(Self {
            destination: header[4..10].try_into().unwrap(),
            source,
            bssid: header[16..22].try_into().unwrap(),
            ssid: ssid.ok_or("missing probe SSID")?,
            channel,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const AP: Ap<'static> = Ap {
        bssid: [2, 1, 2, 3, 4, 5],
        ssid: b"A\x00\xff",
        hidden: false,
        channel: 6,
        interval_tu: 100,
        dtim_period: 3,
    };
    const PHONE: [u8; 6] = [2, 6, 7, 8, 9, 10];

    fn probe(ssid: &[u8]) -> Vec<u8> {
        let mut frame = vec![0x40, 0, 0, 0];
        frame.extend(BROADCAST);
        frame.extend(PHONE);
        frame.extend(BROADCAST);
        frame.extend([0x10, 0, 0, ssid.len() as u8]);
        frame.extend(ssid);
        frame.extend([1, 2, 0x82, 0x84]);
        frame
    }

    // Walk the length-delimited elements independently of the encoder.
    // Compare the selectors against the wire values, not an encode round trip.
    fn check_rsn(frame: &[u8], expected_ssid: &[u8], expected_ids: &[u8], capabilities: u16) {
        assert_eq!(u16::from_le_bytes([frame[34], frame[35]]), 0x11);
        let mut ies = &frame[36..];
        for &id in expected_ids {
            assert_eq!(ies[0], id);
            let (element, tail) = ies.split_at(2 + usize::from(ies[1]));
            match id {
                0 => assert_eq!(&element[2..], expected_ssid),
                48 => {
                    assert_eq!(
                        &element[..20],
                        &[
                            48, 20, 1, 0, 0, 15, 172, 4, 1, 0, 0, 15, 172, 4, 1, 0, 0, 15, 172, 2
                        ]
                    );
                    assert_eq!(&element[20..], &capabilities.to_le_bytes());
                }
                _ => (),
            }
            ies = tail;
        }
        assert!(ies.is_empty());
    }

    #[test]
    fn hidden_rsn_beacons_and_directed_probes_advertise_the_same_profile() {
        let ap = Ap { hidden: true, ..AP };
        let rsn = Rsn::psk_ccmp();
        let beacon = ap.beacon_with_rsn(100, 5, 1, rsn).unwrap();
        check_rsn(&beacon, b"", &[0, 1, 3, 5, 42, 50, 48], 0);
        assert_eq!(&beacon[4..10], &BROADCAST);
        for ssid in [b"".as_slice(), b"other"] {
            assert_eq!(
                ap.probe_response_with_rsn(&probe(ssid), 101, 6, rsn)
                    .unwrap(),
                None
            );
        }
        let mut directed = probe(ap.ssid);
        directed[4..10].copy_from_slice(&ap.bssid);
        directed[16..22].copy_from_slice(&ap.bssid);
        let reply = ap
            .probe_response_with_rsn(&directed, 101, 6, rsn)
            .unwrap()
            .unwrap();
        check_rsn(&reply, ap.ssid, &[0, 1, 3, 42, 50, 48], 0);
        assert_eq!(&reply[4..10], &PHONE);
        directed[21] ^= 1;
        assert_eq!(
            ap.probe_response_with_rsn(&directed, 101, 6, rsn).unwrap(),
            None
        );
    }

    #[test]
    fn visible_wildcard_preserves_explicit_rsn_capabilities_and_open_bytes() {
        let rsn = Rsn::decode(&[
            48, 20, 1, 0, 0, 15, 172, 4, 1, 0, 0, 15, 172, 4, 1, 0, 0, 15, 172, 2, 12, 0,
        ])
        .unwrap();
        let beacon = AP.beacon_with_rsn(10, 1, 0, rsn).unwrap();
        check_rsn(&beacon, AP.ssid, &[0, 1, 3, 5, 42, 50, 48], 12);
        let request = probe(b"");
        let reply = AP
            .probe_response_with_rsn(&request, 11, 2, rsn)
            .unwrap()
            .unwrap();
        check_rsn(&reply, AP.ssid, &[0, 1, 3, 42, 50, 48], 12);
        for (mut advertised, open) in [
            (beacon, AP.beacon(10, 1, 0).unwrap()),
            (reply, AP.probe_response(&request, 11, 2).unwrap().unwrap()),
        ] {
            advertised.truncate(advertised.len() - 22);
            advertised[34] &= !0x10;
            assert_eq!(advertised, open);
        }
        assert!(AP.beacon_with_rsn(0, 0, 3, rsn).is_err());
        assert!(
            AP.probe_response_with_rsn(&request[..24], 0, 0, rsn)
                .is_err()
        );
    }

    #[test]
    fn beacon_fields_and_empty_traffic_bitmap() {
        let frame = AP.beacon(0x0807060504030201, 0xabc, 2).unwrap();
        assert_eq!(&frame[..10], &[0x80, 0, 0, 0, 255, 255, 255, 255, 255, 255]);
        assert_eq!(&frame[10..16], &AP.bssid);
        assert_eq!(&frame[16..22], &AP.bssid);
        assert_eq!(
            &frame[22..36],
            &[0xc0, 0xab, 1, 2, 3, 4, 5, 6, 7, 8, 100, 0, 1, 0]
        );
        assert_eq!(
            &frame[36..],
            &[
                0, 3, 65, 0, 255, 1, 8, 130, 132, 139, 150, 12, 18, 24, 36, 3, 1, 6, 5, 4, 2, 3, 0,
                0, 42, 1, 0, 50, 4, 48, 72, 96, 108
            ]
        );
    }

    #[test]
    fn hidden_beacons_and_directed_responses() {
        let hidden = Ap { hidden: true, ..AP };
        let beacon = hidden.beacon(0, 0, 0).unwrap();
        assert_eq!(&beacon[36..38], &[0, 0]);
        assert_eq!(&beacon[51..57], &[5, 4, 0, 3, 0, 0]);
        assert_eq!(hidden.probe_response(&probe(b""), 0, 0).unwrap(), None);
        let mut directed = probe(AP.ssid);
        directed[4..10].copy_from_slice(&AP.bssid);
        directed[16..22].copy_from_slice(&AP.bssid);
        directed.extend([3, 1, 6, 221, 2, 10, 20]);
        let response = hidden
            .probe_response(&directed, 500, 4095)
            .unwrap()
            .unwrap();
        assert_eq!(
            response,
            AP.probe_response(&probe(b""), 500, 4095).unwrap().unwrap()
        );
        assert_eq!(response[0], 0x50);
        assert_eq!(&response[4..10], &PHONE);
        assert_eq!(&response[22..26], &[0xf0, 0xff, 244, 1]);
        let mut expected = AP.beacon(500, 4095, 0).unwrap();
        expected.drain(54..60); // TIM is beacon-only
        assert_eq!(&response[10..], &expected[10..]);
    }

    #[test]
    fn ignores_nonmatching_probes() {
        for extra in [4, 10, 16] {
            let mut other = probe(AP.ssid);
            other[extra..extra + 6].copy_from_slice(if extra == 10 { &AP.bssid } else { &PHONE });
            assert_eq!(AP.probe_response(&other, 0, 0).unwrap(), None);
        }
        let mut other = probe(AP.ssid);
        other.extend([3, 1, 11]);
        assert_eq!(AP.probe_response(&other, 0, 0).unwrap(), None);
        assert_eq!(AP.probe_response(&probe(b"A"), 0, 0).unwrap(), None);
    }

    #[test]
    fn malformed_probes_fail_without_partial_responses() {
        let frame = probe(AP.ssid);
        for end in 0..frame.len() {
            assert!(AP.probe_response(&frame[..end], 0, 0).is_err());
        }
        for (offset, byte) in [(0, 0x50), (1, 4), (1, 0x80), (10, 1), (22, 1)] {
            let mut bad = frame.clone();
            bad[offset] = byte;
            assert!(AP.probe_response(&bad, 0, 0).is_err());
        }
        for suffix in [&[0, 0][..], &[1, 1, 2], &[3, 0], &[221], &[221, 2, 1]] {
            let mut bad = frame.clone();
            bad.extend(suffix);
            assert!(AP.probe_response(&bad, 0, 0).is_err());
        }
        assert!(AP.probe_response(&probe(&[1; 33]), 0, 0).is_err());
    }

    #[test]
    fn rejects_invalid_ap_and_timing_inputs() {
        for bad in [
            Ap { channel: 12, ..AP },
            Ap { ssid: b"", ..AP },
            Ap {
                ssid: &[0; 33],
                ..AP
            },
            Ap {
                bssid: BROADCAST,
                ..AP
            },
            Ap {
                bssid: [0; 6],
                ..AP
            },
            Ap {
                interval_tu: 0,
                ..AP
            },
            Ap {
                dtim_period: 0,
                ..AP
            },
        ] {
            assert!(bad.beacon(0, 0, 0).is_err());
            assert!(bad.probe_response(&probe(b""), 0, 0).is_err());
        }
        assert!(AP.beacon(0, 4096, 0).is_err());
        assert!(AP.beacon(0, 0, 3).is_err());
    }
}
