//! LE ACL supervision, Bluetooth Core 5.4 Vol 6 Part B §§4.5, 4.5.2,
//! 4.5.3, 4.5.5 and 4.5.12. Only explicit radio input advances this clock.
use super::{ConnectionParameters, Controller};
use serde::{Deserialize, Serialize};

/// Radio observations for a peripheral with a raw CONNECT_IND link.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkEvent {
    /// Check for loss between connection events.
    Poll,
    /// Start of the first peer packet in an event, on the correct channel with matching access
    /// address. This includes empty PDUs. The caller supplies the CRC result.
    Packet { crc_ok: bool },
}

// CONNECT_IND at LE 1M is 44 octets including preamble, access address and CRC.
const CONNECT_US: u64 = 44 * 8;
const UNIT_US: u64 = 1_250;

// Core 6.2 Vol 6 Part B §§2.3.3.1, 4.2.2, 4.2.4 and 4.5.7. The central's
// advertised SCA class gives the worst-case drift in parts per million.
// The transmitter contributes up to 16 µs instantaneous deviation. The
// simulated receiver has constant frequency with no additional jitter.
// https://www.bluetooth.com/wp-content/uploads/Files/Specification/HTML/Core-62/out/en/low-energy-controller/link-layer-specification.html
const SCA_PPM: [u64; 8] = [500, 250, 150, 100, 75, 50, 30, 20];
const SLEEP_JITTER_US: u64 = 16;
const IFS_US: u64 = 150;

const SCALE: u128 = 1_000_000;

// Keep fractional receiver ticks until the comparison. Rounding once per
// interval would lose slow drift across missed events. Received packets
// synchronize phase without changing the oscillator frequency.
#[derive(Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SleepClock {
    drift_ppm: i16,
    accuracy_ppm: u16,
}

impl SleepClock {
    fn valid(self) -> bool {
        self.accuracy_ppm <= 500 && self.drift_ppm.unsigned_abs() <= self.accuracy_ppm
    }

    fn rate(self) -> u128 {
        (1_000_000 + i32::from(self.drift_ppm)) as u128
    }

    fn combined_ppm(self, p: &ConnectionParameters) -> u64 {
        SCA_PPM[usize::from(p.clock_accuracy)] + u64::from(self.accuracy_ppm)
    }

    fn widening(self, p: &ConnectionParameters, elapsed: u64) -> u64 {
        let allowance = u128::from(elapsed) * u128::from(self.combined_ppm(p));
        SLEEP_JITTER_US + allowance.div_ceil(SCALE) as u64
    }

    // Earliest external tick reaching this receiver time.
    fn first_tick(self, local: u64) -> Option<u64> {
        (u128::from(local) * SCALE)
            .div_ceil(self.rate())
            .try_into()
            .ok()
    }

    // Last external tick within the inclusive receiver window.
    fn last_tick(self, local: u64) -> Option<u64> {
        (u128::from(local) * SCALE / self.rate()).try_into().ok()
    }
}

#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Sync {
    event: u64,
    at_us: u64,
}

#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Supervision {
    request_us: u64,
    now_us: u64,
    anchor_us: Option<u64>,
    last_valid_us: Option<u64>,
    #[serde(default)]
    sync: Option<Sync>,
    #[serde(default)]
    clock: SleepClock,
}

impl Supervision {
    pub fn new(request_us: u64, params: &ConnectionParameters) -> Result<Self, String> {
        let timer = Self {
            request_us,
            now_us: request_us,
            anchor_us: None,
            last_valid_us: None,
            sync: None,
            clock: SleepClock::default(),
        };
        timer
            .deadline(params)
            .ok_or("LE establishment deadline overflow")?;
        Ok(timer)
    }

    // During setup the last synchronization is the start of CONNECT_IND.
    // Widen both edges using the delay to the nominal end of this window.
    fn setup_window(self, p: &ConnectionParameters, index: u64) -> Option<(u64, u64)> {
        let start =
            CONNECT_US + (1 + u64::from(p.window_offset) + index * u64::from(p.interval)) * UNIT_US;
        let end = start + u64::from(p.window_size) * UNIT_US;
        let margin = self.clock.widening(p, end);
        Some((
            self.request_us
                .checked_add(self.clock.first_tick(start.checked_sub(margin)?)?)?,
            self.request_us
                .checked_add(self.clock.last_tick(end.checked_add(margin)?)?)?,
        ))
    }

    fn setup_index(self, p: &ConnectionParameters, at: u64) -> Option<u64> {
        (0..6).find(|&i| {
            self.setup_window(p, i)
                .is_some_and(|(start, end)| (start..=end).contains(&at))
        })
    }

    // Older checkpoints stored only the first anchor and latest valid PDU.
    // They used ideal periods relative to the first anchor.
    fn last_sync(self, p: &ConnectionParameters) -> Option<Sync> {
        if let Some(sync) = self.sync {
            return Some(sync);
        }
        if self.clock != SleepClock::default() {
            return None;
        }
        let first = self.anchor_us?;
        let interval = u64::from(p.interval) * UNIT_US;
        let periods = self.last_valid_us.unwrap_or(first).checked_sub(first)? / interval;
        Some(Sync {
            event: self.setup_index(p, first)? + periods,
            at_us: first + periods * interval,
        })
    }

    // Each observation represents one event anchor. Only a new event can
    // synchronize the radio. A duplicate cannot keep a silent link alive.
    pub(super) fn event_index(self, p: &ConnectionParameters, at: u64) -> Option<u64> {
        if self.anchor_us.is_none() {
            return self.setup_index(p, at);
        }
        let sync = self.last_sync(p)?;
        let interval = u64::from(p.interval) * UNIT_US;
        let delta = u128::from(at.checked_sub(sync.at_us)?) * self.clock.rate();
        let period = u128::from(interval) * SCALE;
        let periods = u64::try_from((delta + period / 2) / period).ok()?;
        let nominal = periods.checked_mul(interval)?;
        let margin = self.clock.widening(p, nominal);
        if periods == 0
            || margin >= interval / 2 - IFS_US
            || delta.abs_diff(u128::from(nominal) * SCALE) > u128::from(margin) * SCALE
        {
            return None;
        }
        sync.event.checked_add(periods)
    }

    fn deadline(self, p: &ConnectionParameters) -> Option<u64> {
        if self.anchor_us.is_none() {
            // The first packet can start exactly at the end of the sixth
            // window. Expire on the following microsecond.
            return self.setup_window(p, 5)?.1.checked_add(1);
        }
        // Even a bad CRC establishes the anchor, but only a valid packet
        // resets the timer originally started at the end of CONNECT_IND.
        let base = self
            .last_valid_us
            .or_else(|| self.request_us.checked_add(CONNECT_US))?;
        let timeout = base.checked_add(u64::from(p.timeout) * 10_000)?;
        // §4.2.4 limits widening to strictly less than half an interval
        // minus T_IFS. Invert the rounded-up ppm formula for the first
        // microsecond where the two neighboring events become ambiguous.
        let limit = u64::from(p.interval) * UNIT_US / 2 - IFS_US;
        let ppm = self.clock.combined_ppm(p);
        let loss = (limit - SLEEP_JITTER_US - 1) * 1_000_000 / ppm + 1;
        Some(
            timeout.min(
                self.last_sync(p)?
                    .at_us
                    .saturating_add(self.clock.first_tick(loss)?),
            ),
        )
    }

    pub(super) fn anchored(self) -> bool {
        self.anchor_us.is_some()
    }

    pub fn valid(self, p: &ConnectionParameters) -> bool {
        self.clock.valid()
            && self.request_us <= self.now_us
            && self
                .deadline(p)
                .is_some_and(|deadline| self.now_us < deadline)
            && match self.anchor_us {
                None => self.last_valid_us.is_none() && self.sync.is_none(),
                Some(anchor) => {
                    let Some(index) = self.setup_index(p, anchor) else {
                        return false;
                    };
                    let Some(sync) = self.last_sync(p) else {
                        return false;
                    };
                    let Some(periods) = sync.event.checked_sub(index) else {
                        return false;
                    };
                    let interval = u64::from(p.interval) * UNIT_US;
                    let expected = u128::from(periods) * u128::from(interval);
                    let allowance =
                        u128::from(periods) * u128::from(self.clock.widening(p, interval));
                    (anchor..=self.now_us).contains(&sync.at_us)
                        && (u128::from(sync.at_us - anchor) * self.clock.rate())
                            .abs_diff(expected * SCALE)
                            <= allowance * SCALE
                        && self.last_valid_us.is_none_or(|time| {
                            (anchor..=self.now_us).contains(&time)
                                && (self.sync.is_none() || time <= sync.at_us)
                        })
                }
            }
    }
}

impl Controller {
    /// Select a constant peripheral sleep oscillator immediately after a timed
    /// CONNECT_IND, before advancing the link clock. Positive drift runs fast.
    /// The absolute drift must fit the receiver accuracy bound (at most 500 ppm).
    /// Both default to zero on each connection. The clock affects receive
    /// windows and synchronization loss only. Packet timestamps, active-radio
    /// spacing and supervision timeout remain in external microseconds.
    pub fn set_link_clock_ppm(&mut self, drift_ppm: i16, accuracy_ppm: u16) -> Result<(), String> {
        let clock = SleepClock {
            drift_ppm,
            accuracy_ppm,
        };
        if !clock.valid() {
            return Err("invalid LE sleep clock accuracy or drift".into());
        }
        let mut timer = self.supervision.ok_or("no timed LE link")?;
        if timer.now_us != timer.request_us || timer.anchored() {
            return Err("LE link clock already advanced".into());
        }
        timer.clock = clock;
        timer
            .deadline(self.parameters.as_ref().ok_or("missing LE parameters")?)
            .ok_or("LE establishment deadline overflow")?;
        self.supervision = Some(timer);
        Ok(())
    }

    /// Packet start time of the last valid peer PDU on this link, in the
    /// same advertising-relative microseconds as [Self::link_deadline_us].
    pub fn last_valid_packet_us(&self) -> Option<u64> {
        self.supervision?.last_valid_us
    }

    /// Earliest loss tick in microseconds since advertising enable, using
    /// the same time origin as [Self::connect_ind_at]. None for an absent
    /// link, a synthetic link, or a checkpoint without radio timestamps.
    pub fn link_deadline_us(&self) -> Option<u64> {
        self.supervision?.deadline(self.parameters.as_ref()?)
    }

    /// Advance the peripheral's link clock using the advertising time origin
    /// even after advertising has stopped. Returns any H4 disconnection event.
    /// The caller supplies the first packet of each received event, even
    /// if its payload is empty. Intra-event packet exchanges are unmodeled.
    /// Host commands and virtual L2CAP traffic alone never advance supervision.
    pub fn link_event_at(&mut self, elapsed_us: u64, event: LinkEvent) -> Result<Vec<u8>, String> {
        if self.exchange.is_some() && matches!(event, LinkEvent::Packet { .. }) {
            return Err("packet-level LE link requires a complete data packet".into());
        }
        self.observe_link(elapsed_us, event)
    }

    pub(super) fn observe_link(
        &mut self,
        elapsed_us: u64,
        event: LinkEvent,
    ) -> Result<Vec<u8>, String> {
        let (Some(mut timer), Some(p)) = (self.supervision, self.parameters.as_ref()) else {
            return match event {
                LinkEvent::Poll => Ok(Vec::new()),
                LinkEvent::Packet { .. } => Err("no timed LE link".into()),
            };
        };
        if elapsed_us < timer.now_us {
            return Err("nonmonotonic LE link time".into());
        }
        let deadline = timer.deadline(p).ok_or("invalid LE link deadline")?;
        if elapsed_us >= deadline {
            return Ok(self.disconnect(if timer.anchor_us.is_some() {
                0x08
            } else {
                0x3e
            }));
        }
        timer.now_us = elapsed_us;
        if let LinkEvent::Packet { crc_ok } = event {
            let Some(index) = timer.event_index(p, elapsed_us) else {
                if timer.anchor_us.is_none() {
                    return Err("first LE packet outside transmit windows".into());
                }
                self.supervision = Some(timer);
                return Ok(Vec::new());
            };
            timer.anchor_us.get_or_insert(elapsed_us);
            // §4.5.7 requires synchronization even on a CRC mismatch.
            timer.sync = Some(Sync {
                event: index,
                at_us: elapsed_us,
            });
            if crc_ok {
                timer.last_valid_us = Some(elapsed_us);
            }
            if elapsed_us
                >= timer
                    .deadline(p)
                    .ok_or("LE supervision deadline overflow")?
            {
                return Ok(self.disconnect(0x08));
            }
        }
        self.supervision = Some(timer);
        Ok(Vec::new())
    }
}
