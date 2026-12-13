//! Offline primary open and WPA2-Personal AP hypotheses, not a firmware trace or boot proof.
//! Run cargo run -p fujimod-emulator-parts-cyw43455 --example ap_probe
//! for one JSON object per profile. Continue after BCME errors to inventory
//! unsupported operations. Later failures may depend on earlier failures.
//!
//! DHD role selection, beacon parameters, SSID and 10 s LINK wait:
//! <https://android.googlesource.com/kernel/amlogic-tv-modules/dhd-driver/+/refs/tags/android-tv-10.0.0_r0.1/bcmdhd.100.10.315.x/wl_cfg80211.c#10562>
//! Linux primary AP path (marks AP_CREATED locally without waiting):
//! <https://github.com/torvalds/linux/blob/v6.12/drivers/net/wireless/broadcom/brcm80211/brcmfmac/cfg80211.c#L5174-L5292>
//! <https://github.com/torvalds/linux/blob/v6.12/drivers/net/wireless/broadcom/brcm80211/brcmfmac/fwil_types.h#L482-L512>

use fujimod_emulator_parts_cyw43455_fullmac::station::Station;
use fujimod_emulator_parts_cyw43455_wire::{
    self as wire, Channel, SdpcmHeader, event,
    rsn::{self, Rsn},
};
use serde_json::{Value, json};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Profile {
    Dhd,
    Linux,
}

struct Control {
    name: &'static str,
    cmd: u32,
    set: bool,
    bytes: Vec<u8>,
}

fn ioctl(name: &'static str, cmd: u32, set: bool, value: u32) -> Control {
    Control {
        name,
        cmd,
        set,
        bytes: value.to_le_bytes().to_vec(),
    }
}

fn var(name: &'static str, set: bool, value: &[u8]) -> Control {
    let bytes = [name.as_bytes(), &[0], value].concat();
    Control {
        name,
        cmd: if set { 263 } else { 262 },
        set,
        bytes,
    }
}

fn controls(profile: Profile) -> Vec<Control> {
    configure(
        profile,
        ["auth", "wsec", "wpa_auth"]
            .into_iter()
            .map(|name| var(name, true, &[0; 4]))
            .collect(),
    )
}

// Both drivers translate an RSN element with one PTK replay counter into
// wme_bss_disable=1 and set AES_ENABLED | SES_OW_ENABLED for CCMP.
// <https://android.googlesource.com/kernel/amlogic-tv-modules/dhd-driver/+/refs/tags/android-tv-10.0.0_r0.1/bcmdhd.100.10.315.x/wl_cfg80211.c#9941>
// <https://github.com/torvalds/linux/blob/v6.12/drivers/net/wireless/broadcom/brcm80211/brcmfmac/cfg80211.c#L4672-L4753>
fn protected_controls(profile: Profile) -> Vec<Control> {
    let set = |name, value: u32| var(name, true, &value.to_le_bytes());
    let mut security = vec![set("wme_bss_disable", 1), set("auth", 0), set("wsec", 0x44)];
    if profile == Profile::Linux {
        security.push(set("mfp", 0));
    }
    security.push(set("wpa_auth", 0x80));
    configure(profile, security)
}

fn configure(profile: Profile, security: Vec<Control>) -> Vec<Control> {
    let dhd = profile == Profile::Dhd;
    let mut mask = vec![0; if dhd { 20 } else { 25 }];
    let read_mask = var("event_msgs", false, &mask);
    mask[event::LINK as usize / 8] |= 1 << (event::LINK % 8);
    let mut ops = vec![var("event_msgs", true, &mask), read_mask];
    let channel = var("chanspec", true, &0x1001u32.to_le_bytes());
    let beacon = ioctl("SET_BCNPRD", 76, true, 100);
    let dtim = ioctl("SET_DTIMPRD", 78, true, 2);
    let infra = || ioctl("SET_INFRA", 20, true, 1);
    let ap = ioctl("SET_AP", 118, true, 1);
    let up = ioctl("UP", 2, true, 1);
    if dhd {
        ops.extend([channel, beacon, dtim]);
        ops.extend(security);
        // Probe the !ap && !apsta branch even if role queries fail.
        ops.extend([
            infra(),
            ioctl("GET_AP", 117, false, 0),
            var("apsta", false, &[0; 4]),
            ioctl("DOWN", 3, true, 0),
            var("apsta", true, &1u32.to_le_bytes()),
            ap,
            ioctl("SET_PM", 86, true, 0),
            infra(),
            up,
            var("wsec", false, &[0; 4]),
        ]);
    } else {
        ops.extend([
            beacon,
            dtim,
            ioctl("DOWN", 3, true, 1),
            var("apsta", true, &[0; 4]),
            infra(),
            ap,
            channel,
            up,
        ]);
        ops.extend(security);
    }
    // DHD sends just wl_ssid_t. Linux sends the whole brcmf_join_params,
    // including its 16-byte zeroed, naturally aligned association parameters.
    let mut bytes = vec![0; if dhd { 36 } else { 52 }];
    bytes[..4].copy_from_slice(&5u32.to_le_bytes());
    bytes[4..9].copy_from_slice(b"probe");
    ops.push(Control {
        name: "SET_SSID",
        cmd: 26,
        set: true,
        bytes,
    });
    if !dhd {
        ops.push(var("closednet", true, &[0; 4]));
    }
    ops
}

fn request(op: &Control, sequence: u8) -> Result<Vec<u8>, String> {
    let flags = (u32::from(sequence) << 16) | (u32::from(op.set) << 1);
    let mut payload = Vec::new();
    for word in [op.cmd, op.bytes.len() as u32, flags, 0] {
        payload.extend(word.to_le_bytes());
    }
    payload.extend(&op.bytes);
    let mut bytes = vec![0; (12 + payload.len()).next_multiple_of(4)];
    wire::encode_sdpcm(
        SdpcmHeader {
            sequence,
            channel: Channel::Control,
            next_length_units: 0,
            flow_control: 0,
            transmit_window: 0,
        },
        &[],
        &payload,
        &mut bytes,
    )
    .map_err(|e| e.to_string())?;
    Ok(bytes)
}

#[derive(Default)]
struct Observations {
    replies: Vec<Value>,
    events: Vec<Value>,
    subscribed: bool,
    link_up: bool,
    failures: usize,
}

impl Observations {
    fn receive(
        &mut self,
        station: &mut Station,
        mut expected: Option<(u8, &Control)>,
        ms: u64,
    ) -> Result<(), String> {
        while station.pending() {
            let mut buf = [0; 8192 + 28];
            station.read(&mut buf)?;
            let (frame, _) = wire::decode_sdpcm(&buf)
                .map_err(|e| e.to_string())?
                .ok_or("empty reply")?;
            let data = frame.payload;
            match frame.header.channel {
                Channel::Control => {
                    let (seq, op) = expected.take().ok_or("unexpected reply")?;
                    if data.len() < 16 {
                        return Err("short BCDC reply".into());
                    }
                    let word = |i: usize| u32::from_le_bytes(data[i..i + 4].try_into().unwrap());
                    let status = word(12) as i32;
                    if word(0) != op.cmd
                        || word(8) >> 16 != u32::from(seq)
                        || (word(8) & 1 != 0) != (status != 0)
                    {
                        return Err("mismatched BCDC reply".into());
                    }
                    if op.name == "event_msgs" && !op.set && status == 0 {
                        self.subscribed = data.get(18).is_some_and(|b| b & 1 != 0);
                    }
                    self.failures += usize::from(status != 0);
                    self.replies.push(json!({"id":seq,"cmd":op.cmd,"name":op.name,"set":op.set,"bytes":op.bytes.len(),"status":status,"reported_length":word(4)}));
                }
                Channel::Event => {
                    let bdc = wire::decode_bdc(data).map_err(|e| e.to_string())?;
                    let e = event::decode(bdc.ethernet)?;
                    self.link_up |= e.event_type == event::LINK
                        && e.flags & 1 != 0
                        && e.status == 0
                        && e.reason == 0
                        && e.ifidx == 0
                        && e.bsscfgidx == 0;
                    self.events.push(json!({"ms":ms,"type":e.event_type,"flags":e.flags,"status":e.status,"reason":e.reason,"interface":e.ifidx,"bss":e.bsscfgidx}));
                }
                Channel::Data => return Err("unexpected data".into()),
            }
        }
        if expected.is_some() {
            return Err("missing BCDC reply".into());
        }
        Ok(())
    }
}

const BSSID: [u8; 6] = [2, 0, 0, 0, 0, 1];
const PEER: [u8; 6] = [2, 0, 0, 0, 0, 2];

fn peer_request(subtype: u8, sequence: u16, fixed: &[u8]) -> Vec<u8> {
    let mut frame = vec![subtype, 0, 0, 0];
    frame.extend(BSSID);
    frame.extend(PEER);
    frame.extend(BSSID);
    frame.extend((sequence << 4).to_le_bytes());
    frame.extend(fixed);
    if subtype != 0xb0 {
        frame.extend([0, 5]);
        frame.extend(b"probe");
        frame.extend([1, 4, 0x82, 0x84, 0x8b, 0x96]);
    }
    frame
}

// Read the on-air bytes independently of the controller's schedule.
fn describe(frame: &[u8], ms: u64) -> Result<Value, String> {
    let (header, mut ies) = frame.split_at_checked(36).ok_or("short management frame")?;
    let mut report = json!({
        "ms": ms, "subtype": header[0] >> 4,
        "sequence": u16::from_le_bytes([header[22],header[23]]) >> 4,
        "tsf_us": u64::from_le_bytes(header[24..32].try_into().unwrap()),
        "interval_tu": u16::from_le_bytes([header[32],header[33]]),
        "ap_addresses_match": header[10..16] == BSSID && header[16..22] == BSSID,
        "destination_matches": header[4..10] == if header[0] == 0x80 { [255; 6] } else { PEER },
    });
    while !ies.is_empty() {
        let [id, len, rest @ ..] = ies else {
            return Err("short element header".into());
        };
        let (bytes, next) = rest
            .split_at_checked(usize::from(*len))
            .ok_or("short element")?;
        match (*id, bytes) {
            (0, ssid) => report["ssid_matches"] = json!(ssid == b"probe"),
            (3, [channel]) => report["channel"] = json!(channel),
            (5, [count, period, ..]) => {
                report["dtim_count"] = json!(count);
                report["dtim_period"] = json!(period);
            }
            _ => (),
        }
        ies = next;
    }
    Ok(report)
}

fn resume(station: &mut Station) -> Result<(), String> {
    let saved = station.checkpoint()?;
    let mut fresh = Station::unassociated(BSSID)?;
    fresh.validate_checkpoint(&saved)?;
    fresh.restore_checkpoint(&saved)?;
    *station = fresh;
    Ok(())
}

fn join(station: &mut Station) -> Result<Value, String> {
    let auth = peer_request(0xb0, 1, &[0, 0, 1, 0, 0, 0]);
    if station.association_response(6, &auth)?.is_some() {
        return Err("authentication answered on the wrong channel".into());
    }
    let exchange = |station: &mut Station, request: &[u8], subtype| -> Result<Vec<u8>, String> {
        let frame = station
            .association_response(1, request)?
            .ok_or("missing AP response")?;
        if frame.len() < 30
            || frame[0] != subtype
            || frame[4..10] != PEER
            || frame[10..16] != BSSID
            || frame[16..22] != BSSID
        {
            return Err("unexpected AP response header".into());
        }
        Ok(frame)
    };
    let authenticated = exchange(station, &auth, 0xb0)?;
    resume(station)?;
    let before = station.associated_peer();
    let request = peer_request(0, 2, &[1, 0, 10, 0]);
    let joined = exchange(station, &request, 0x10)?;
    let peer = station.associated_peer();
    resume(station)?;
    let sequence = |frame: &[u8]| u16::from_le_bytes([frame[22], frame[23]]) >> 4;
    Ok(json!({
        "authentication_sequence":sequence(&authenticated),
        "open_transaction_two":authenticated[24..] == [0,0,2,0,0,0],
        "unassociated_after_auth_restore":before.is_none(),
        "association_sequence":sequence(&joined),
        "status":u16::from_le_bytes([joined[26],joined[27]]),
        "aid":u16::from_le_bytes([joined[28],joined[29]]) & 0x7ff,
        "peer_matches":peer == Some(PEER),
        "peer_restored":station.associated_peer() == Some(PEER)
    }))
}

fn stop(station: &mut Station, seq: u8) -> Result<Value, String> {
    // Record teardown separately from the driver's original LINK-up wait.
    let mut teardown = Observations::default();
    let down = ioctl("DOWN", 3, true, 0);
    station.write(&request(&down, seq)?, 10_000)?;
    teardown.receive(station, Some((seq, &down)), 10_000)?;
    let cleared = station.associated_peer().is_none();
    resume(station)?;
    station.poll(10_001)?;
    teardown.receive(station, None, 10_001)?;
    Ok(
        json!({"status":teardown.replies[0]["status"], "events":teardown.events,
        "peer_cleared":cleared, "inactive_after_restore":station.associated_peer().is_none()
            && station.next_beacon_ms().is_none()
            && station.association_response(1, &peer_request(0xb0,3,&[0,0,1,0,0,0]))?.is_none()}),
    )
}

fn initialize(ops: &[Control]) -> Result<(Station, Observations), String> {
    let mut station = Station::unassociated(BSSID)?;
    let mut seen = Observations::default();
    for (index, op) in ops.iter().enumerate() {
        let seq = u8::try_from(index).map_err(|_| "too many controls")?;
        station.write(&request(op, seq)?, 0)?;
        seen.receive(&mut station, Some((seq, op)), 0)?;
    }
    Ok((station, seen))
}

fn probe(profile: Profile, ops: &[Control]) -> Result<Value, String> {
    let (mut station, mut seen) = initialize(ops)?;
    // Observe selected slots only. At 100 TU the second slot starts at
    // 103.4 ms. Skip slots 2 and 3, then restore before probing the active AP.
    let mut beacons = Vec::new();
    let mut response = None;
    let mut restored = false;
    let mut association = None;
    for ms in 0..=10_000 {
        station.poll(ms)?;
        seen.receive(&mut station, None, ms)?;
        if matches!(ms, 0 | 1 | 103 | 104 | 411 | 512 | 513)
            && let Some(frame) = station.beacon()?
        {
            let mut row = describe(&frame, ms)?;
            row["next_ms"] = json!(station.next_beacon_ms());
            beacons.push(row);
            if station.beacon()?.is_some() {
                return Err("duplicate beacon at the same clock tick".into());
            }
        }
        if ms == 412 && seen.link_up {
            resume(&mut station)?;
            restored = true;
            let request = peer_request(0x40, 0, &[]);
            if station.probe_response(6, &request)?.is_some() {
                return Err("off-channel probe received a response".into());
            }
            response = station
                .probe_response(1, &request)?
                .map(|frame| describe(&frame, ms))
                .transpose()?;
        }
        if ms == 514 && seen.link_up {
            association = Some(join(&mut station)?);
        }
    }
    let teardown = if association.is_some() {
        Some(stop(
            &mut station,
            u8::try_from(ops.len()).map_err(|_| "too many controls")?,
        )?)
    } else {
        None
    };
    Ok(
        json!({"profile":match profile {Profile::Dhd=>"dhd",Profile::Linux=>"linux"},
        "synthetic":true,"controls":seen.replies,"failed_controls":seen.failures,
        "link_subscribed":seen.subscribed,"events":seen.events,"link_missing":!seen.link_up,
        "beacons":beacons, "checkpoint_restored":restored, "directed_response":response,
        "association":association,"teardown":teardown,
        "driver_waits_for_link":profile==Profile::Dhd}),
    )
}

// Check both the Privacy bit and exactly one compatible RSN element.
// Advertising a suite does not establish key possession or encrypt data.
fn advertises_psk(frame: &[u8]) -> bool {
    let Some((header, mut ies)) = frame.split_at_checked(36) else {
        return false;
    };
    if header[34] & 0x10 == 0 {
        return false;
    }
    let mut found = false;
    while !ies.is_empty() {
        let Some(&len) = ies.get(1) else {
            return false;
        };
        let Some((ie, rest)) = ies.split_at_checked(2 + usize::from(len)) else {
            return false;
        };
        if ie[0] == 48 {
            if found
                || Rsn::decode(ie)
                    .and_then(|ap| rsn::negotiate(ap, Rsn::psk_ccmp()))
                    .is_err()
            {
                return false;
            }
            found = true;
        }
        ies = rest;
    }
    found
}

// Retry association with the same authenticated peer and a matching RSN
// element. The association status alone says nothing about key exchange.
fn rsn_association(station: &mut Station) -> Result<Option<u16>, String> {
    let mut request = peer_request(0, 3, &[0x11, 0, 10, 0]);
    request.extend(Rsn::psk_ccmp().encode());
    let Some(response) = station.association_response(1, &request)? else {
        return Ok(None);
    };
    if response.len() < 30
        || response[0] != 0x10
        || response[4..10] != PEER
        || response[10..16] != BSSID
        || response[16..22] != BSSID
    {
        return Err("unexpected RSN association response".into());
    }
    let status = u16::from_le_bytes([response[26], response[27]]);
    if status == 0 && (response[24] & 0x10 == 0 || response[28..30] != [1, 0xc0]) {
        return Err("missing privacy or peer identifier in association response".into());
    }
    Ok(Some(status))
}

fn protected_probe(profile: Profile, ops: &[Control]) -> Result<Value, String> {
    let (mut station, mut seen) = initialize(ops)?;
    let mut beacons = 0;
    let mut incompatible = false;
    for ms in 0..=10_000 {
        station.poll(ms)?;
        seen.receive(&mut station, None, ms)?;
        if let Some(frame) = station.beacon()? {
            beacons += 1;
            incompatible |= !advertises_psk(&frame);
        }
    }
    resume(&mut station)?;
    let probe = station.probe_response(1, &peer_request(0x40, 0, &[]))?;
    incompatible |= probe.as_deref().is_some_and(|frame| !advertises_psk(frame));
    // Open System authentication can succeed on WPA2. An association
    // request without the RSN element must not admit an open peer.
    let auth = peer_request(0xb0, 1, &[0, 0, 1, 0, 0, 0]);
    let mut open_status = None;
    let mut rsn_status = None;
    if let Some(response) = station.association_response(1, &auth)? {
        if response.get(24..) != Some(&[0, 0, 2, 0, 0, 0]) {
            return Err("unexpected open system authentication response".into());
        }
        let bare = peer_request(0, 2, &[1, 0, 10, 0]);
        if let Some(reply) = station.association_response(1, &bare)? {
            if reply.len() < 30 || reply[0] != 0x10 {
                return Err("unexpected association response".into());
            }
            open_status = Some(u16::from_le_bytes([reply[26], reply[27]]));
        }
    }
    let open_peer = open_status == Some(0) || station.associated_peer().is_some();
    if !open_peer && open_status.is_some() {
        rsn_status = rsn_association(&mut station)?;
    }
    let associated = station.associated_peer() == Some(PEER);
    resume(&mut station)?;
    Ok(json!({
        "profile":match profile {Profile::Dhd=>"dhd-wpa2-psk",Profile::Linux=>"linux-wpa2-psk"},
        "synthetic":true,"controls":seen.replies,"failed_controls":seen.failures,
        "link_subscribed":seen.subscribed,"events":seen.events,"link_missing":!seen.link_up,
        "driver_waits_for_link":profile==Profile::Dhd,"beacon_count":beacons,
        "probe_answered":probe.is_some(),"incompatible_advertisement":incompatible,
        "open_peer_accepted":open_peer, "open_status":open_status,
        "rsn_status":rsn_status, "rsn_peer_restored":!open_peer && associated
            && station.associated_peer()==Some(PEER)
    }))
}

fn main() -> Result<(), String> {
    for profile in [Profile::Dhd, Profile::Linux] {
        println!("{}", probe(profile, &controls(profile))?);
    }
    for profile in [Profile::Dhd, Profile::Linux] {
        println!(
            "{}",
            protected_probe(profile, &protected_controls(profile))?
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protected_setup_never_falls_back_to_open() {
        for profile in [Profile::Dhd, Profile::Linux] {
            let report = protected_probe(profile, &protected_controls(profile)).unwrap();
            assert_eq!(report["incompatible_advertisement"], false, "{report}");
            assert_eq!(report["open_peer_accepted"], false, "{report}");
            assert_eq!(report["failed_controls"], 0, "{report}");
            assert_eq!(report["link_subscribed"], true);
            assert_eq!(report["link_missing"], false);
            assert_eq!(report["probe_answered"], true);
            assert!(report["beacon_count"].as_u64().unwrap() > 0);
            assert_eq!(report["open_status"], 10); // Unsupported capabilities.
            assert_eq!(report["rsn_status"], 0);
            assert_eq!(report["rsn_peer_restored"], true);

            // Negative control: the same observer must catch an open BSS.
            let open = protected_probe(profile, &controls(profile)).unwrap();
            assert_eq!(open["incompatible_advertisement"], true);
            assert_eq!(open["open_peer_accepted"], true);
        }
    }

    #[test]
    fn privacy_and_a_single_compatible_rsn_are_both_required() {
        let mut beacon = vec![0; 36];
        beacon[0] = 0x80;
        let ie = Rsn::psk_ccmp().encode();
        beacon.extend(&ie);
        assert!(!advertises_psk(&beacon));
        beacon[34] = 0x10;
        assert!(advertises_psk(&beacon));
        beacon.extend(ie);
        assert!(!advertises_psk(&beacon));
    }

    #[test]
    fn both_primary_profiles_activate_once_and_resume_the_same_radio_clock() {
        for profile in [Profile::Dhd, Profile::Linux] {
            let report = probe(profile, &controls(profile)).unwrap();
            assert_eq!(report["failed_controls"], 0, "{report}");
            assert_eq!(report["link_subscribed"], true);
            assert_eq!(
                report["events"],
                json!([{"ms":1, "type":event::LINK, "flags":1,
                "status":0, "reason":0, "interface":0, "bss":0}])
            );
            assert_eq!(report["checkpoint_restored"], true);
            let rows = report["beacons"].as_array().unwrap();
            assert_eq!(rows.len(), 4);
            // The unobserved slots still advance sequence and DTIM. Only the
            // directed response consumes an extra sequence number at 412 ms.
            for (row, (ms, slot, sequence, next)) in rows.iter().zip([
                (1, 0, 0, 104),
                (104, 1, 1, 206),
                (411, 4, 4, 513),
                (513, 5, 6, 616),
            ]) {
                assert_eq!(row["ms"], ms);
                assert_eq!(row["next_ms"], next);
                assert_eq!(row["subtype"], 8);
                assert_eq!(row["sequence"], sequence);
                assert_eq!(row["dtim_period"], 2);
                assert_eq!(row["dtim_count"], slot % 2);
                assert_eq!(row["tsf_us"], slot * 100 * 1024);
            }
            let reply = &report["directed_response"];
            assert_eq!(reply["subtype"], 5);
            assert_eq!(reply["sequence"], 5);
            assert_eq!(reply["tsf_us"], 411_000);
            assert!(reply.get("dtim_count").is_none());
            for frame in rows.iter().chain([reply]) {
                assert_eq!(frame["interval_tu"], 100);
                assert_eq!(frame["channel"], 1);
                assert_eq!(frame["ap_addresses_match"], true);
                assert_eq!(frame["destination_matches"], true);
                assert_eq!(frame["ssid_matches"], true);
            }
        }
    }

    #[test]
    fn open_peer_survives_association_checkpoints_and_clears_on_down() {
        for profile in [Profile::Dhd, Profile::Linux] {
            let report = probe(profile, &controls(profile)).unwrap();
            assert_eq!(
                report["association"],
                json!({
                    "authentication_sequence":7,"open_transaction_two":true,
                    "unassociated_after_auth_restore":true,
                    "association_sequence":8,"status":0,"aid":1,
                    "peer_matches":true,"peer_restored":true
                })
            );
            assert_eq!(
                report["teardown"],
                json!({
                    "status":0, "peer_cleared":true,"inactive_after_restore":true,
                    "events":[{"ms":10001,"type":event::LINK,"flags":0,"status":0,
                        "reason":4,"interface":0,"bss":0}]
                })
            );
        }
    }

    fn active(profile: Profile) -> (Station, u8) {
        activate(&controls(profile))
    }

    fn activate(ops: &[Control]) -> (Station, u8) {
        let (mut station, mut seen) = initialize(ops).unwrap();
        station.poll(1).unwrap();
        seen.receive(&mut station, None, 1).unwrap();
        assert_eq!(seen.failures, 0);
        assert!(seen.link_up);
        assert!(station.associated_peer().is_none());
        (station, ops.len() as u8)
    }

    fn ethernet(destination: [u8; 6], source: [u8; 6]) -> Vec<u8> {
        // Local experimental EtherType, with a non-word-aligned payload.
        let mut frame = destination.to_vec();
        frame.extend(source);
        frame.extend([0x88, 0xb5]);
        frame.extend(0..47);
        frame
    }

    fn host_send(station: &mut Station, seq: u8, ms: u64) -> Vec<u8> {
        let frame = ethernet(PEER, BSSID);
        host_write(station, seq, ms, &frame);
        frame
    }

    fn host_write(station: &mut Station, seq: u8, ms: u64, frame: &[u8]) {
        let mut bdc = vec![0x20, 0, 0, 0];
        bdc.extend(frame);
        let mut transfer = vec![0; (12 + bdc.len()).next_multiple_of(4)];
        wire::encode_sdpcm(
            SdpcmHeader {
                sequence: seq,
                channel: Channel::Data,
                next_length_units: 0,
                flow_control: 0,
                transmit_window: 0,
            },
            &[],
            &bdc,
            &mut transfer,
        )
        .unwrap();
        station.write(&transfer, ms).unwrap();
        // Bus credit does not imply delivery to a peer.
        let mut credit = [0; 12];
        station.read(&mut credit).unwrap();
        let (header, used) = wire::decode_sdpcm(&credit).unwrap().unwrap();
        assert_eq!(used, 12);
        assert_eq!(header.header.channel, Channel::Data);
        assert!(header.payload.is_empty());
        assert!(!station.pending());
    }

    fn host_receive(station: &mut Station, expected: &[u8]) {
        // Restore in the middle of a BDC header. The FIFO must resume at
        // the same byte and preserve the original frame length, not padding.
        let mut transfer = [0; 512];
        station.read(&mut transfer[..14]).unwrap();
        assert!(station.pending());
        resume(station).unwrap();
        station.read(&mut transfer[14..]).unwrap();
        let (frame, used) = wire::decode_sdpcm(&transfer).unwrap().unwrap();
        assert_eq!(frame.header.channel, Channel::Data);
        assert_eq!(used, 16 + expected.len());
        let packet = wire::decode_bdc(frame.payload).unwrap();
        assert_eq!(packet.header.interface, 0);
        assert_eq!(packet.ethernet, expected);
        assert!(!station.pending());
    }

    #[test]
    fn protected_association_only_carries_eapol_before_keys() {
        for profile in [Profile::Dhd, Profile::Linux] {
            let (mut station, seq) = activate(&protected_controls(profile));
            let auth = peer_request(0xb0, 1, &[0, 0, 1, 0, 0, 0]);
            let reply = station.association_response(1, &auth).unwrap().unwrap();
            assert_eq!(&reply[24..], &[0, 0, 2, 0, 0, 0]);
            // A Privacy bit without the negotiated element is insufficient.
            let missing = peer_request(0, 2, &[0x11, 0, 10, 0]);
            let reply = station.association_response(1, &missing).unwrap().unwrap();
            assert_eq!(&reply[26..28], &[40, 0]);
            assert!(station.associated_peer().is_none());
            assert_eq!(rsn_association(&mut station).unwrap(), Some(0));
            resume(&mut station).unwrap();
            assert_eq!(station.associated_peer(), Some(PEER));

            let plain = ethernet(BSSID, PEER);
            let inbound = wire::data::from_peer(BSSID, PEER, &plain, 4).unwrap();
            assert!(!station.receive_data(1, &inbound).unwrap());
            assert!(!station.pending());
            host_send(&mut station, seq, 1);
            assert!(station.take_data().is_none());

            // Synthetic unicast EAPOL-Start and EAP Request Identity.
            // Neither message contains a key or authorizes ordinary traffic.
            let start = [&BSSID[..], &PEER, &[0x88, 0x8e, 2, 1, 0, 0]].concat();
            let mpdu = wire::data::from_peer(BSSID, PEER, &start, 5).unwrap();
            assert!(station.receive_data(1, &mpdu).unwrap());
            host_receive(&mut station, &start);
            let identity = [&PEER[..], &BSSID, &[0x88, 0x8e, 2, 0, 0, 5, 1, 1, 0, 5, 1]].concat();
            host_write(&mut station, seq + 1, 1, &identity);
            resume(&mut station).unwrap();
            let outbound = station.take_data().unwrap();
            assert_eq!(
                wire::data::to_peer(BSSID, PEER, &outbound).unwrap(),
                Some(identity)
            );
            host_send(&mut station, seq + 2, 1);
            assert!(station.take_data().is_none());
            assert!(!station.receive_data(1, &inbound).unwrap());
            assert!(!station.pending());
        }
    }

    #[test]
    fn data_crosses_the_open_bss_only_while_the_peer_is_associated() {
        for profile in [Profile::Dhd, Profile::Linux] {
            let (mut station, seq) = active(profile);
            let inbound = ethernet(BSSID, PEER);
            let packet = wire::data::from_peer(BSSID, PEER, &inbound, 3).unwrap();
            assert!(!station.receive_data(1, &packet).unwrap());
            host_send(&mut station, seq, 1);
            assert!(station.take_data().is_none());

            assert_eq!(join(&mut station).unwrap()["peer_restored"], true);
            let sent = host_send(&mut station, seq + 1, 1);
            resume(&mut station).unwrap();
            let outbound = station.take_data().unwrap();
            assert_eq!(
                wire::data::to_peer(BSSID, PEER, &outbound).unwrap(),
                Some(sent)
            );
            assert!(station.take_data().is_none());
            assert!(!station.receive_data(6, &packet).unwrap());
            assert!(!station.pending());
            assert!(station.receive_data(1, &packet).unwrap());
            host_receive(&mut station, &inbound);

            // Leave a transmit packet queued. DOWN must retire it even
            // across a restore, so a later session cannot consume it.
            host_send(&mut station, seq + 2, 1);
            assert_eq!(stop(&mut station, seq + 3).unwrap()["status"], 0);
            assert!(station.take_data().is_none());
            assert!(!station.receive_data(1, &packet).unwrap());
            host_send(&mut station, seq + 4, 10_001);
            assert!(station.take_data().is_none());
        }
    }

    #[test]
    fn restored_peer_suppresses_only_previously_delivered_retries() {
        let (mut station, _) = active(Profile::Dhd);
        assert_eq!(join(&mut station).unwrap()["peer_restored"], true);
        let incoming = ethernet(BSSID, PEER);
        let packet = |seq| wire::data::from_peer(BSSID, PEER, &incoming, seq).unwrap();
        let mut first = packet(3);
        assert!(!station.receive_data(6, &first).unwrap());
        first[1] |= 0x08; // Retry of a transmission missed on another channel.
        assert!(station.receive_data(1, &first).unwrap());
        // Checkpoint inside the pending host delivery. Resume and drain it
        // before the same Retry arrives again from the peer.
        host_receive(&mut station, &incoming);
        assert!(!station.receive_data(1, &first).unwrap());
        assert!(!station.pending());
        let mut next = packet(4);
        next[1] |= 0x08;
        assert!(station.receive_data(1, &next).unwrap());
        host_receive(&mut station, &incoming);
        assert!(!station.receive_data(1, &next).unwrap());
        assert!(!station.pending());
        // The same sequence alone cannot identify a retry.
        assert!(station.receive_data(1, &packet(4)).unwrap());
        host_receive(&mut station, &incoming);
    }

    #[test]
    fn peer_multicast_obeys_restored_host_membership() {
        let (mut station, seq) = active(Profile::Dhd);
        assert_eq!(join(&mut station).unwrap()["peer_matches"], true);
        let group = [1, 0, 0x5e, 0, 0, 0xfb];
        let incoming = ethernet(group, PEER);
        let peer_packet =
            |sequence| wire::data::from_peer(BSSID, PEER, &incoming, sequence).unwrap();
        assert!(!station.receive_data(1, &peer_packet(3)).unwrap());
        assert!(!station.pending());
        let mut list = 1u32.to_le_bytes().to_vec();
        list.extend(group);
        let op = var("mcast_list", true, &list);
        station.write(&request(&op, seq).unwrap(), 1).unwrap();
        let mut seen = Observations::default();
        seen.receive(&mut station, Some((seq, &op)), 1).unwrap();
        assert_eq!(seen.failures, 0);
        resume(&mut station).unwrap();
        let other = ethernet([1, 0, 0x5e, 0, 0, 1], PEER);
        let unrelated = wire::data::from_peer(BSSID, PEER, &other, 4).unwrap();
        assert!(!station.receive_data(1, &unrelated).unwrap());
        assert!(!station.pending());
        assert!(station.receive_data(1, &peer_packet(5)).unwrap());
        host_receive(&mut station, &incoming);
    }

    #[test]
    fn negative_reply_does_not_hide_later_controls_or_mask_readback() {
        for profile in [Profile::Dhd, Profile::Linux] {
            let mut ops = controls(profile);
            ops.insert(0, var("probe_unknown", false, &[0; 4]));
            let report = probe(profile, &ops).unwrap();
            let replies = report["controls"].as_array().unwrap();
            assert_eq!(replies.len(), ops.len());
            assert_eq!(replies[0]["status"], -23);
            assert_eq!(report["link_subscribed"], true);
            let ssid = replies.iter().find(|r| r["cmd"] == 26).unwrap();
            assert_eq!(ssid["bytes"], if profile == Profile::Dhd { 36 } else { 52 });
            assert_eq!(
                replies.last().unwrap()["name"],
                if profile == Profile::Dhd {
                    "SET_SSID"
                } else {
                    "closednet"
                }
            );
        }
    }

    #[test]
    fn subscription_alone_does_not_activate_a_bss() {
        let report = probe(Profile::Dhd, &controls(Profile::Dhd)[..2]).unwrap();
        assert_eq!(report["failed_controls"], 0);
        assert_eq!(report["link_missing"], true);
        assert_eq!(report["events"], json!([]));
    }
}
