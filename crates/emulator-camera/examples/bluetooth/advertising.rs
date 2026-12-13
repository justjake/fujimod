//! Legacy advertising peer. Cycle observes payloads passively. Only a phone
//! initiating a connection sends a scan request.
use fujimod_emulator_devices::Cx;
use fujimod_emulator_ip_arm::pl011::{Advertisement, Pl011, RadioAdvertisement, packet};
use serde::Serialize;
use sha2::{Digest, Sha256};

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Event {
    Original,
    Changed,
    Disabled,
    Resumed,
    Restored,
}

#[derive(Default)]
pub struct Cycle {
    original: Option<Advertisement>,
    last: Option<Advertisement>,
    changed: bool,
}

impl Cycle {
    pub fn sample(&mut self, current: Option<Advertisement>) -> Option<Event> {
        if current == self.last {
            return None;
        }
        self.last = current;
        let Some(report) = &self.last else {
            return Some(Event::Disabled);
        };
        let Some(original) = &self.original else {
            self.original = Some(report.clone());
            return Some(Event::Original);
        };
        if report == original {
            return Some(if self.changed {
                self.changed = false;
                Event::Restored
            } else {
                Event::Resumed
            });
        }
        // Rotating the address alone doesn't demonstrate a payload change.
        self.changed |=
            report.data != original.data || report.scan_response != original.scan_response;
        Some(Event::Changed)
    }
}

/// A scanning phone must observe a matching ADV_IND again to initiate.
/// The same packet cannot support both SCAN_REQ and a connection request.
#[derive(Default)]
pub struct Initiator {
    pending: Option<RadioAdvertisement>,
    scanned: Option<Advertisement>,
    deadline: Option<u64>,
}

pub enum Discovery {
    Scanned(Advertisement),
    Connected,
}

impl Initiator {
    pub fn deadline(&self) -> Option<u64> {
        self.deadline
    }

    /// Follow an ideal 100% duty-cycle scanner, listening on a single
    /// primary channel for each 10 ms window, starting on channel 37.
    pub fn poll(
        &mut self,
        port: &mut Pl011,
        cx: &mut Cx<'_>,
        rate: u64,
        scanner: [u8; 6],
    ) -> Result<Option<Discovery>, String> {
        let now = cx.now();
        if self.deadline.is_some_and(|tick| now < tick) {
            return Ok(None);
        }
        self.deadline = None;
        if let Some(packet) = self.pending.take()
            && now == packet.request_tick
            && let Some(adv) = decode(&packet)?
        {
            self.deadline = port.bluetooth_advertising_tick(rate)?;
            if self.scanned.as_ref() == Some(&adv) {
                let request = packet::advertising(&connect_ind(&adv, scanner, now))?;
                if port.bluetooth_connect_packet_at(cx, rate, packet.channel, &request)? {
                    *self = Self::default();
                    return Ok(Some(Discovery::Connected));
                }
            } else {
                let response = active_scan(port, cx, rate, packet.channel, &adv, scanner)?;
                self.scanned = Some(adv.clone());
                return Ok(Some(Discovery::Scanned(Advertisement {
                    scan_response: response.unwrap_or_default(),
                    ..adv
                })));
            }
        }
        // A slice can end after advertising became active. Discard missed
        // opportunities. Never send a late response with a backdated clock.
        while let Some(tick) = port.bluetooth_advertising_tick(rate)? {
            if tick > now {
                self.deadline = Some(tick);
                break;
            }
            let packet = port
                .bluetooth_transmit_packet(cx, rate)?
                .ok_or("missing due advertisement")?;
            let window = u128::from(tick) * 100 / u128::from(rate);
            if packet.request_tick > now && packet.channel == 37 + (window % 3) as u8 {
                self.deadline = Some(packet.request_tick);
                self.pending = Some(packet);
                break;
            }
        }
        Ok(None)
    }
}

fn decode(packet: &RadioAdvertisement) -> Result<Option<Advertisement>, String> {
    let Some(pdu) = packet::advertising_pdu(&packet.bytes)? else {
        return Ok(None);
    };
    if !(8..=39).contains(&pdu.len()) || pdu[0] & !0x40 != 0 || usize::from(pdu[1]) + 2 != pdu.len()
    {
        return Err("invalid ADV_IND".into());
    }
    Ok(Some(Advertisement {
        address_type: pdu[0] >> 6,
        address: pdu[2..8].try_into().unwrap(),
        data: pdu[8..].to_vec(),
        scan_response: Vec::new(),
    }))
}

/// Construct a legacy CONNECT_IND (Core Vol 6 Part B §2.3.3.1).
/// The virtual phone uses the board tick and both addresses for replayable
/// link values. This is a simulation source, with no physical entropy.
fn connect_ind(adv: &Advertisement, scanner: [u8; 6], tick: u64) -> [u8; 36] {
    let mut pdu = [0; 36];
    pdu[0] = 5 | (adv.address_type << 7);
    pdu[1] = 34;
    pdu[2..8].copy_from_slice(&scanner);
    pdu[8..14].copy_from_slice(&adv.address);
    let seed = Sha256::new()
        .chain_update(&pdu[..14])
        .chain_update(tick.to_le_bytes())
        .finalize();
    // §2.1.2: high octet 0xa1 supplies three transitions and differs from
    // the advertising AA. Three 100xxx10 octets bound runs and transitions.
    for (byte, random) in pdu[14..17].iter_mut().zip(&seed[..3]) {
        *byte = 0x82 | (random & 0x1c);
    }
    pdu[17] = 0xa1;
    pdu[18..21].copy_from_slice(&seed[3..6]);
    // §4.5.3: 352 µs for CONNECT_IND at LE 1M, then a 1.25 ms delay,
    // 21 x 1.25 ms offset and 2 x 1.25 ms window. The first packet may
    // start 27.852–30.352 ms after this request. This includes +30 ms
    // from the session clock rounded down to whole milliseconds.
    pdu[21] = 2;
    pdu[22..24].copy_from_slice(&21u16.to_le_bytes());
    pdu[24..26].copy_from_slice(&INTERVAL.to_le_bytes()); // 30 ms interval
    // Peripheral latency zero. Supervision timeout 200 x 10 ms.
    pdu[28..30].copy_from_slice(&200u16.to_le_bytes());
    pdu[30..35].copy_from_slice(&[0xff, 0xff, 0xff, 0xff, 0x1f]);
    pdu[35] = 5 + seed[6] % 12; // Hop increment 5–16, SCA 0.
    pdu
}

/// SCAN_REQ from a public scanner. Match the typed AdvA before accepting
/// SCAN_RSP data. A silent peripheral still has a usable advertisement.
fn active_scan(
    port: &mut Pl011,
    cx: &mut Cx<'_>,
    rate: u64,
    channel: u8,
    adv: &Advertisement,
    scanner: [u8; 6],
) -> Result<Option<Vec<u8>>, String> {
    let mut request = [0; 14];
    request[0] = 3 | (adv.address_type << 7);
    request[1] = 12;
    request[2..8].copy_from_slice(&scanner);
    request[8..].copy_from_slice(&adv.address);
    let request = packet::advertising(&request)?;
    let Some(bytes) = port.bluetooth_scan_request_packet_at(cx, rate, channel, &request)? else {
        return Ok(None);
    };
    let Some(response) = packet::advertising_pdu(&bytes)? else {
        return Ok(None);
    };
    if !(8..=39).contains(&response.len())
        || response[0] != 4 | (adv.address_type << 6)
        || usize::from(response[1]) + 2 != response.len()
        || response[2..8] != adv.address
    {
        return Err("invalid or mismatched legacy scan response".into());
    }
    Ok(Some(response[8..].to_vec()))
}

const INTERVAL: u16 = 24;
const INTERVAL_US: u64 = INTERVAL as u64 * 1250;

/// A connection event starts with an explicit empty data PDU even while
/// the ATT client is idle. ACL delivery remains a separate host transport.
#[derive(Clone, Copy, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConnectionEvents {
    first: u64,
    next: u64,
}

impl ConnectionEvents {
    pub fn new(first: u64) -> Self {
        Self { first, next: first }
    }

    pub fn deadline(&self) -> u64 {
        self.next
    }

    pub fn validate(&self, now: u64, rate: u64) -> Result<(), String> {
        if self.first > now || self.next <= now {
            return Err("invalid saved phone event phase".into());
        }
        let mut expected = Self::new(self.first);
        if expected.advance(now, rate)?.is_none() || expected.next != self.next {
            return Err("invalid saved phone event deadline".into());
        }
        Ok(())
    }

    fn advance(&mut self, now: u64, rate: u64) -> Result<Option<u128>, String> {
        // Round absolute deadlines once. Never fill in missed radio events
        // with packets at old timestamps, or drift by rounding each interval.
        let period = u128::from(rate) * u128::from(INTERVAL_US);
        let index = (u128::from(now - self.first) * 1_000_000)
            .checked_div(period)
            .ok_or("zero phone clock rate")?;
        let tick = |i: u128| {
            u64::try_from((i * period).div_ceil(1_000_000))
                .ok()
                .and_then(|delta| self.first.checked_add(delta))
                .ok_or("phone connection deadline overflow")
        };
        self.next = tick(index + 1)?;
        if tick(index)? != now {
            return Ok(None);
        }
        Ok(Some(index))
    }

    pub fn poll(&mut self, port: &mut Pl011, cx: &mut Cx<'_>, rate: u64) -> Result<bool, String> {
        let now = cx.now();
        if now < self.next {
            return Ok(false);
        }
        let Some(index) = self.advance(now, rate)? else {
            return Ok(false);
        };
        let Some(link) = port.bluetooth_connection_parameters() else {
            return Ok(false);
        };
        if link.interval != INTERVAL {
            return Err("unexpected phone connection interval".into());
        }
        let index = u64::try_from(index).map_err(|_| "phone event index overflow")?;
        let channel = link.data_channel(index).ok_or("no LE data channel")?;
        let bytes = packet::data(link, &[1, 0])?;
        port.bluetooth_data_packet_at(cx, rate, channel, &bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fujimod_emulator_devices::{Cx, Device, test_host::recording::RecordingHost};
    use fujimod_emulator_ip_arm::pl011::{BluetoothConfig, BluetoothModel, Pl011};

    #[test]
    fn uart_observes_replacement_and_exact_restoration_without_a_connection() {
        let mut uart = Pl011::with_bluetooth(
            super::super::UART_BASE,
            None,
            BluetoothConfig {
                model: BluetoothModel::Standard,
                address: [1, 2, 3, 4, 5, 6],
            },
        )
        .unwrap();
        let mut host = RecordingHost::default();
        let mut cycle = Cycle::default();
        let mut command = |opcode: u8, args: &[u8]| {
            let mut cx = Cx::new(&mut host, 0, 0, 0);
            let base = uart.base();
            for b in [1, opcode, 0x20, args.len() as u8]
                .into_iter()
                .chain(args.iter().copied())
            {
                uart.write(&mut cx, base, 1, b.into());
            }
            for value in [4, 14, 4, 1, opcode, 0x20, 0] {
                assert_eq!(uart.read(&mut cx, base, 1), u64::from(value));
            }
            assert!(!cx.is_unmodeled());
            cycle.sample(uart.bluetooth_advertisement())
        };
        let field = |tag| {
            let mut bytes = [0; 32];
            bytes[..4].copy_from_slice(&[3, 2, 9, tag]);
            bytes
        };
        assert_eq!(command(8, &field(b'A')), None);
        assert_eq!(command(10, &[1]), Some(Event::Original));
        assert_eq!(command(8, &field(b'A')), None);
        assert_eq!(command(10, &[0]), Some(Event::Disabled));
        assert_eq!(command(10, &[1]), Some(Event::Resumed));
        assert_eq!(command(8, &field(b'B')), Some(Event::Changed));
        assert_eq!(command(9, &field(b'C')), Some(Event::Changed));
        assert_eq!(command(10, &[0]), Some(Event::Disabled));
        assert_eq!(command(8, &field(b'A')), None);
        assert_eq!(command(10, &[1]), Some(Event::Changed));
        assert_eq!(command(9, &[0; 32]), Some(Event::Restored));
    }

    #[test]
    fn listed_phone_scans_then_connects_on_a_later_advertisement() {
        let mut port = Pl011::with_bluetooth(
            super::super::UART_BASE,
            None,
            BluetoothConfig {
                model: BluetoothModel::Standard,
                address: [1, 2, 3, 4, 5, 6],
            },
        )
        .unwrap();
        let mut host = RecordingHost::default();
        let mut cx = Cx::new(&mut host, 0, 0, 0);
        let base = port.base();
        let scanner = super::super::phone::ADDRESS;
        let mut entry = [0; 7];
        entry[1..].copy_from_slice(&scanner);
        let mut scan = [0; 32];
        scan[..4].copy_from_slice(&[3, 2, 9, b'X']);
        for (opcode, args) in [
            (
                6u8,
                &[0x20, 0, 0x20, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 7, 1][..],
            ),
            (5, &[1, 2, 3, 4, 5, 0xc6]),
            (0x11, &entry),
            (9, &scan),
            (10, &[1]),
        ] {
            for byte in [1, opcode, 0x20, args.len() as u8]
                .into_iter()
                .chain(args.iter().copied())
            {
                port.write(&mut cx, base, 1, byte.into());
            }
            for byte in [4, 14, 4, 1, opcode, 0x20, 0] {
                assert_eq!(port.read(&mut cx, base, 1), u64::from(byte));
            }
            assert_eq!(cx.refusal(), None);
        }
        let mut adv = port.bluetooth_advertisement().unwrap();
        assert!(adv.scan_response.is_empty());
        // Repeat the same opportunity with an unlisted scanner and
        // with a mismatched AdvA type. Neither may receive scan data.
        let before = port.checkpoint().unwrap();
        for (address, kind) in [([4; 6], adv.address_type), (scanner, 0)] {
            host.now = 0;
            let (packet, at) = port
                .bluetooth_transmit(&mut Cx::new(&mut host, 0, 0, 0), 1_000_000)
                .unwrap()
                .unwrap();
            host.now = at;
            let mut target = adv.clone();
            target.address_type = kind;
            assert_eq!(
                active_scan(
                    &mut port,
                    &mut Cx::new(&mut host, 0, 0, 0),
                    1_000_000,
                    packet.channel,
                    &target,
                    address
                )
                .unwrap(),
                None
            );
            port.restore_checkpoint(&before).unwrap();
        }
        let mut phone = Initiator::default();
        let rate = 1_000_000;
        let mut reports = Vec::new();
        for _ in 0..40 {
            host.now = phone.deadline().unwrap_or(0);
            let mut cx = Cx::new(&mut host, 0, 0, 0);
            match phone.poll(&mut port, &mut cx, rate, scanner).unwrap() {
                Some(Discovery::Scanned(report)) => {
                    adv.scan_response = vec![2, 9, b'X'];
                    assert_eq!(report, adv);
                    assert!(port.bluetooth_advertisement().is_some());
                    reports.push(host.now);
                }
                Some(Discovery::Connected) => {
                    assert_eq!(reports.len(), 1);
                    assert!(host.now > reports[0]);
                    assert!(port.bluetooth_advertisement().is_none());
                    assert_eq!(phone.deadline(), None);
                    let link = port.bluetooth_connection_parameters().unwrap();
                    assert_eq!((link.initiator_type, link.initiator), (0, scanner));
                    assert_eq!(
                        (
                            link.interval,
                            link.latency,
                            link.timeout,
                            link.clock_accuracy
                        ),
                        (24, 0, 200, 0)
                    );
                    let first = 352 + 1250 * (1 + u64::from(link.window_offset));
                    let last = first + 1250 * u64::from(link.window_size);
                    let scheduled = 30_000 - host.now % 1000;
                    assert!((first..=last).contains(&scheduled));
                    let anchor = host.now + scheduled;
                    let mut events = ConnectionEvents::new(anchor);
                    // Idle ATT periods still contain real empty PDUs on hopping channels.
                    for i in 0..80 {
                        host.now = anchor + i * 30_000;
                        assert_eq!(events.deadline(), host.now);
                        assert!(
                            events
                                .poll(&mut port, &mut Cx::new(&mut host, 0, 0, 0), rate)
                                .unwrap()
                        );
                        assert_eq!(
                            port.bluetooth_link_deadline(rate).unwrap(),
                            Some(host.now + 2_000_000)
                        );
                    }
                    let expiry = port.bluetooth_link_deadline(rate).unwrap();
                    host.now = events.deadline() + 1;
                    assert!(
                        !events
                            .poll(&mut port, &mut Cx::new(&mut host, 0, 0, 0), rate)
                            .unwrap()
                    );
                    assert_eq!(port.bluetooth_link_deadline(rate).unwrap(), expiry);
                    host.now = events.deadline();
                    assert!(
                        events
                            .poll(&mut port, &mut Cx::new(&mut host, 0, 0, 0), rate)
                            .unwrap()
                    );
                    port.bluetooth_input(
                        &mut Cx::new(&mut host, 0, 0, 0),
                        fujimod_emulator_ip_arm::pl011::Central::Disconnect,
                    )
                    .unwrap();
                    assert_eq!(port.bluetooth_link_deadline(rate).unwrap(), None);
                    return;
                }
                None => {}
            }
        }
        panic!("did not connect after a scan");
    }

    #[test]
    fn changing_only_the_address_cannot_complete_a_cycle() {
        let mut cycle = Cycle::default();
        let mut report = Advertisement {
            address_type: 0,
            address: [1; 6],
            data: vec![2, 1, 6],
            scan_response: vec![],
        };
        assert_eq!(cycle.sample(Some(report.clone())), Some(Event::Original));
        report.address[0] = 2;
        assert_eq!(cycle.sample(Some(report.clone())), Some(Event::Changed));
        report.address[0] = 1;
        assert_eq!(cycle.sample(Some(report)), Some(Event::Resumed));
    }
}

#[test]
fn saved_connection_event_retains_the_original_channel_phase() {
    let mut events = ConnectionEvents::new(10);
    assert_eq!(events.advance(10 + 9831, 32768).unwrap(), Some(10));
    events.validate(9841, 32768).unwrap();
    assert!(events.validate(9840, 32768).is_err());
    assert!(events.validate(9842, 32768).is_err());
    assert!(events.validate(9841, 0).is_err());
    events.next += 1;
    assert!(events.validate(9841, 32768).is_err());
}
