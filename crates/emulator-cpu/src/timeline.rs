//! Deterministic guest time: instruction-derived fractional ticks and stable
//! device deadlines. No host clock, sleep, sampling or wall-time conversion.
//!
//! Processors execute in parallel virtual time. The shared frontier (`now`,
//! `phase`) is the position of the furthest-ahead processor; every other
//! runnable processor lags it by a count of instruction entries. A lagging
//! processor's entries first catch it up and advance the frontier only beyond
//! it, so over a span of T ticks every busy processor may execute T ticks'
//! worth of entries. A waiting processor consumes none: it idles at the
//! frontier. One busy processor advances the frontier by each of its entries.
use serde_json::{Value, json};
use std::collections::BTreeSet;

/// Instructions per board tick. The representation is retained because a
/// checkpoint's fractional phase uses units of 1/numerator ticks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ratio {
    numerator: u64,
    denominator: u64,
}
impl serde::Serialize for Ratio {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serde::Serialize::serialize(&self.parts(), serializer)
    }
}
impl<'de> serde::Deserialize<'de> for Ratio {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let (numerator, denominator) =
            <(u64, u64) as serde::Deserialize>::deserialize(deserializer)?;
        Self::new(numerator, denominator).map_err(serde::de::Error::custom)
    }
}
impl Ratio {
    pub fn new(numerator: u64, denominator: u64) -> Result<Self, String> {
        if numerator == 0 || denominator == 0 || numerator > 1 << 32 || denominator > 1 << 32 {
            return Err("instructions-per-tick ratio must have positive bounded components".into());
        }
        Ok(Self {
            numerator,
            denominator,
        })
    }
    pub fn parts(self) -> (u64, u64) {
        (self.numerator, self.denominator)
    }
    /// Whole ticks and retained phase, using a wide intermediate so a bulk
    /// block and individually observed instructions produce the same result.
    pub fn advance_phase(self, phase: u64, entries: u64) -> Result<(u128, u64), String> {
        if phase >= self.numerator {
            return Err("clock phase exceeds its ratio".into());
        }
        if entries == 1 && self.denominator <= self.numerator {
            let phase = phase + self.denominator;
            return Ok(if phase >= self.numerator {
                (1, phase - self.numerator)
            } else {
                (0, phase)
            });
        }
        // The common span fits 64 bits; the wide form is the same value.
        if let Some(fraction) = entries
            .checked_mul(self.denominator)
            .and_then(|span| span.checked_add(phase))
        {
            return Ok((
                u128::from(fraction / self.numerator),
                fraction % self.numerator,
            ));
        }
        let fraction = u128::from(phase) + u128::from(entries) * u128::from(self.denominator);
        Ok((
            fraction / u128::from(self.numerator),
            (fraction % u128::from(self.numerator)) as u64,
        ))
    }
    /// Entries until the first tick at/after a deadline. With a ratio below
    /// one, an entry can cross several ticks; the scheduler must service those
    /// deadlines rather than attributing the whole span to one late callback.
    pub fn budget(self, now: u64, phase: u64, deadline: u64) -> Result<u64, String> {
        if phase >= self.numerator {
            return Err("clock phase exceeds its ratio".into());
        }
        if now >= deadline {
            return Ok(0);
        }
        // `phase < numerator` and `deadline > now` keep the difference positive.
        if let Some(span) = (deadline - now).checked_mul(self.numerator) {
            return Ok((span - phase).div_ceil(self.denominator));
        }
        let need = u128::from(deadline - now) * u128::from(self.numerator) - u128::from(phase);
        Ok(need
            .div_ceil(u128::from(self.denominator))
            .min(u128::from(u64::MAX)) as u64)
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Target {
    DeviceEvent(usize),
    DeviceDeadline(usize),
    ProcessorDeadline(usize),
    /// One proxy target for the next event in a device domain's own queue.
    DomainEvent,
}
impl Target {
    fn fields(self) -> (&'static str, usize) {
        match self {
            Self::DeviceEvent(id) => ("device-event", id),
            Self::DeviceDeadline(id) => ("device-deadline", id),
            Self::ProcessorDeadline(id) => ("processor-deadline", id),
            Self::DomainEvent => ("domain-event", 0),
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Event {
    pub at: u64,
    pub sequence: u64,
    pub target: Target,
    pub token: u64,
}
/// The framework owns this queue and calls a device at the timestamp it
/// removed. Model event tokens handle cancellation; queue order is stable.
#[derive(Clone)]
pub struct Timeline {
    now: u64,
    phase: u64,
    ratio: Ratio,
    sequence: u64,
    queue: BTreeSet<Event>,
    /// Entries each processor is behind the frontier.
    lags: Vec<u64>,
}
impl Timeline {
    pub fn new(ratio: Ratio, processors: usize) -> Result<Self, String> {
        Self::new_at(ratio, processors, 0)
    }
    /// Begin a new powered epoch on the existing virtual-time axis.
    pub fn new_at(ratio: Ratio, processors: usize, start_tick: u64) -> Result<Self, String> {
        if ratio.numerator < ratio.denominator {
            return Err("timeline requires at least one instruction per board tick".into());
        }
        Ok(Self {
            now: start_tick,
            phase: 0,
            ratio,
            sequence: 0,
            queue: BTreeSet::new(),
            lags: vec![0; processors],
        })
    }
    /// The frontier: the furthest-ahead processor's tick.
    pub fn now(&self) -> u64 {
        self.now
    }
    pub fn phase(&self) -> u64 {
        self.phase
    }
    pub fn ratio(&self) -> Ratio {
        self.ratio
    }
    /// Move a domain queue to the board's current position. Due events are
    /// serviced by the caller before it reads the new position.
    pub fn move_to(&mut self, now: u64, phase: u64) -> Result<(), String> {
        if now < self.now {
            return Err("domain timeline moved backward".into());
        }
        self.ratio.advance_phase(phase, 0)?;
        self.now = now;
        self.phase = phase;
        self.lags.fill(0);
        Ok(())
    }
    /// Entries each processor is behind the frontier.
    pub fn lags(&self) -> &[u64] {
        &self.lags
    }
    /// Processors that are not runnable idle at the frontier.
    pub fn park(&mut self, runnable: impl Fn(usize) -> bool) {
        for (core, lag) in self.lags.iter_mut().enumerate() {
            if !runnable(core) {
                *lag = 0;
            }
        }
    }
    /// A device access stalls a lagging processor up to the frontier, so
    /// device time never moves backward and its later entries elapse it.
    pub fn synchronize(&mut self, core: usize) -> Result<(), String> {
        self.lag(core)?;
        self.lags[core] = 0;
        Ok(())
    }
    /// One processor's own position, for its architectural counters.
    pub fn processor_clock(&self, core: usize) -> Result<crate::Clock, String> {
        let (numerator, denominator) = self.ratio.parts();
        // The common position fits 64 bits; the wide form is the same value.
        if let Some(frontier) = self
            .now
            .checked_mul(numerator)
            .and_then(|ticks| ticks.checked_add(self.phase))
            && let Some(behind) = self.lag(core)?.checked_mul(denominator)
        {
            let position = frontier
                .checked_sub(behind)
                .ok_or("processor position precedes guest time zero")?;
            return Ok(crate::Clock {
                now: position / numerator,
                phase: position % numerator,
                ratio: self.ratio,
            });
        }
        let position = (u128::from(self.now) * u128::from(numerator) + u128::from(self.phase))
            .checked_sub(u128::from(self.lag(core)?) * u128::from(denominator))
            .ok_or("processor position precedes guest time zero")?;
        Ok(crate::Clock {
            now: (position / u128::from(numerator)) as u64,
            phase: (position % u128::from(numerator)) as u64,
            ratio: self.ratio,
        })
    }
    fn lag(&self, core: usize) -> Result<u64, String> {
        self.lags
            .get(core)
            .copied()
            .ok_or_else(|| format!("timeline has no processor {core}"))
    }
    pub fn validate_targets(&self, devices: usize, processors: usize) -> Result<(), String> {
        if self.lags.len() != processors {
            return Err("timeline snapshot processor count differs".into());
        }
        for event in &self.queue {
            let valid = match event.target {
                Target::DeviceEvent(id) | Target::DeviceDeadline(id) => id < devices,
                Target::ProcessorDeadline(id) => id < processors,
                Target::DomainEvent => true,
            };
            if !valid {
                return Err("timeline snapshot targets an absent device/processor".into());
            }
        }
        Ok(())
    }
    pub fn next_event(&self) -> Option<Event> {
        self.queue.first().copied()
    }
    pub fn has_target(&self, target: Target) -> bool {
        self.queue.iter().any(|event| event.target == target)
    }
    /// Explicit model events available to a worker for an access within this window.
    pub fn device_events_through(&self, end: u64) -> Vec<Event> {
        self.queue
            .iter()
            .take_while(|event| event.at <= end)
            .filter(|event| matches!(event.target, Target::DeviceEvent(_)))
            .copied()
            .collect()
    }

    pub fn cancel_event(&mut self, sequence: u64) {
        self.queue.retain(|event| event.sequence != sequence);
    }
    /// Cancel an event that a worker already serviced within its window.
    pub fn cancel_known_event(&mut self, event: Event) {
        self.queue.remove(&event);
    }
    /// Replaceable native deadlines use a distinct queue target from explicit
    /// model tokens, so replacing one never cancels a model's other events.
    pub fn cancel_target(&mut self, target: Target) {
        self.queue.retain(|e| e.target != target);
    }
    pub fn schedule(&mut self, target: Target, at: u64, token: u64) -> Result<(), String> {
        if at < self.now {
            return Err("device deadline precedes guest time".into());
        }
        let next = self
            .sequence
            .checked_add(1)
            .ok_or("event sequence exhausted")?;
        self.queue.insert(Event {
            at,
            sequence: self.sequence,
            target,
            token,
        });
        self.sequence = next;
        Ok(())
    }
    /// Entries from the frontier to the next deadline, at most `limit`.
    pub fn budget(&self, limit: u64) -> Result<u64, String> {
        let at = self.next_event().map_or(u64::MAX, |e| e.at);
        Ok(limit.min(self.ratio.budget(self.now, self.phase, at)?))
    }
    /// Entries a processor may execute from its own position before the
    /// frontier would pass the next deadline or `until`, at most `limit`.
    pub fn processor_budget(
        &self,
        core: usize,
        limit: u64,
        until: Option<u64>,
    ) -> Result<u64, String> {
        let at = self
            .next_event()
            .map_or(u64::MAX, |e| e.at)
            .min(until.unwrap_or(u64::MAX));
        Ok(self
            .ratio
            .budget(self.now, self.phase, at)?
            .saturating_add(self.lag(core)?)
            .min(limit))
    }
    /// Account an exactly measured entry count of one processor. Entries
    /// within its lag catch it up; the rest advance the frontier, and every
    /// other runnable processor falls behind by them. The frontier may not
    /// step across an unserviced deadline. A canceled run with unknown
    /// progress cannot call it.
    pub fn advance_processor(
        &mut self,
        core: usize,
        entries: u64,
        runnable: impl Fn(usize) -> bool,
    ) -> Result<(), String> {
        let lag = self.lag(core)?;
        let beyond = entries.saturating_sub(lag);
        self.advance_instructions(beyond)?;
        self.lags[core] = lag.saturating_sub(entries);
        if beyond == 0 {
            return Ok(());
        }
        for (other, lag) in self.lags.iter_mut().enumerate() {
            if other != core && runnable(other) {
                *lag = lag.checked_add(beyond).ok_or("processor lag overflow")?;
            }
        }
        Ok(())
    }
    /// Advance the frontier by an entry count without attributing it to a
    /// processor. It may not step across an unserviced deadline.
    pub fn advance_instructions(&mut self, entries: u64) -> Result<(), String> {
        let (ticks, phase) = self.ratio.advance_phase(self.phase, entries)?;
        let ticks = u64::try_from(ticks).map_err(|_| "guest tick span overflow")?;
        let now = self
            .now
            .checked_add(ticks)
            .ok_or("guest timeline exhausted")?;
        if self.next_event().is_some_and(|e| e.at < now) {
            return Err("CPU entries crossed an unserviced device deadline".into());
        }
        self.now = now;
        self.phase = phase;
        Ok(())
    }
    /// Only the scheduler, after proving every released CPU is in an
    /// architectural wait, may skip unexecuted ticks. Busy loops never qualify.
    pub fn advance_waiting(
        &mut self,
        all_waiting: bool,
        until: Option<u64>,
    ) -> Result<bool, String> {
        if !all_waiting {
            return Err("guest idle advance requires all released CPUs waiting".into());
        }
        let at = match (self.next_event(), until) {
            (Some(e), Some(cap)) => e.at.min(cap),
            (Some(e), None) => e.at,
            (None, Some(cap)) => cap,
            (None, None) => return Ok(false),
        };
        if at < self.now {
            return Err("idle boundary precedes guest time".into());
        }
        self.lags.fill(0);
        self.now = at;
        Ok(true)
    }
    /// Advance an unpowered machine without executing its old device events.
    /// The old powered epoch cannot be resumed after this operation.
    pub fn advance_unpowered(&mut self, at: u64) -> Result<(), String> {
        if at < self.now {
            return Err("unpowered time moved backward".into());
        }
        self.queue.clear();
        self.lags.fill(0);
        self.now = at;
        self.phase = 0;
        Ok(())
    }
    pub fn pop_due(&mut self) -> Option<Event> {
        if self.queue.first().is_some_and(|e| e.at <= self.now) {
            self.queue.pop_first()
        } else {
            None
        }
    }
    /// Full queue, including stable insertion order; inspection has no effects.
    pub fn save(&self) -> Value {
        json!({"version":2,"now":self.now,"phase":self.phase,"ratio":self.ratio.parts(),"sequence":self.sequence,"lags":self.lags,
            "events":self.queue.iter().map(|e|{let (kind,id)=e.target.fields();json!([e.at,e.sequence,kind,id,e.token])}).collect::<Vec<_>>()})
    }
    pub fn restore(state: &Value) -> Result<Self, String> {
        let integer = |key| {
            state[key]
                .as_u64()
                .ok_or_else(|| format!("invalid timeline {key}"))
        };
        if integer("version")? != 2 {
            return Err("unsupported timeline checkpoint version".into());
        }
        let now = integer("now")?;
        let phase = integer("phase")?;
        let sequence = integer("sequence")?;
        let ratio = state["ratio"]
            .as_array()
            .filter(|r| r.len() == 2)
            .ok_or("invalid timeline ratio")?;
        let ratio = Ratio::new(
            ratio[0].as_u64().ok_or("invalid ratio numerator")?,
            ratio[1].as_u64().ok_or("invalid ratio denominator")?,
        )?;
        let lags = state["lags"]
            .as_array()
            .ok_or("invalid timeline lags")?
            .iter()
            .map(|lag| lag.as_u64().ok_or("invalid timeline lag"))
            .collect::<Result<Vec<_>, _>>()?;
        Self::new(ratio, lags.len())?;
        ratio.advance_phase(phase, 0)?;
        let mut queue = BTreeSet::new();
        let mut seen = BTreeSet::new();
        for row in state["events"]
            .as_array()
            .ok_or("invalid timeline events")?
        {
            let row = row
                .as_array()
                .filter(|r| r.len() == 5)
                .ok_or("invalid timeline event")?;
            let at = row[0].as_u64().ok_or("invalid event time")?;
            let sequence_value = row[1].as_u64().ok_or("invalid event sequence")?;
            let id = usize::try_from(row[3].as_u64().ok_or("invalid event target")?)
                .map_err(|_| "event target exceeds host width")?;
            let target = match row[2].as_str() {
                Some("device-event") => Target::DeviceEvent(id),
                Some("device-deadline") => Target::DeviceDeadline(id),
                Some("processor-deadline") => Target::ProcessorDeadline(id),
                Some("domain-event") => Target::DomainEvent,
                _ => return Err("invalid event target kind".into()),
            };
            let token = row[4].as_u64().ok_or("invalid event token")?;
            if at < now || sequence_value >= sequence || !seen.insert(sequence_value) {
                return Err("invalid timeline event ordering".into());
            }
            queue.insert(Event {
                at,
                sequence: sequence_value,
                target,
                token,
            });
        }
        Ok(Self {
            now,
            phase,
            ratio,
            sequence,
            queue,
            lags,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fresh_epoch_keeps_virtual_time_and_starts_with_no_events() {
        let mut timeline = Timeline::new_at(Ratio::new(2, 1).unwrap(), 2, 9000).unwrap();
        assert_eq!(timeline.now(), 9000);
        assert_eq!(timeline.processor_clock(0).unwrap().now, 9000);
        assert_eq!(timeline.next_event(), None);
        assert!(timeline.schedule(Target::DeviceEvent(0), 8999, 0).is_err());
        timeline.schedule(Target::DeviceEvent(0), 9003, 7).unwrap();
        assert!(timeline.advance_waiting(true, None).unwrap());
        assert_eq!(timeline.now(), 9003);
        assert_eq!(timeline.pop_due().unwrap().token, 7);
    }
    #[test]
    fn replacing_a_model_deadline_preserves_explicit_and_processor_events() {
        let mut t = Timeline::new(Ratio::new(1, 1).unwrap(), 1).unwrap();
        t.schedule(Target::DeviceEvent(0), 7, 1).unwrap();
        t.schedule(Target::DeviceDeadline(0), 7, 2).unwrap();
        t.schedule(Target::ProcessorDeadline(0), 7, 3).unwrap();
        let mut t = Timeline::restore(&t.save()).unwrap();
        t.cancel_target(Target::DeviceDeadline(0));
        t.advance_waiting(true, None).unwrap();
        assert_eq!(t.pop_due().unwrap().target, Target::DeviceEvent(0));
        assert_eq!(t.pop_due().unwrap().target, Target::ProcessorDeadline(0));
        assert!(t.pop_due().is_none());
    }
    #[test]
    fn a_worker_can_consume_one_of_several_equal_tick_events() {
        let mut timeline = Timeline::new(Ratio::new(1, 1).unwrap(), 1).unwrap();
        timeline.schedule(Target::DeviceEvent(0), 12, 4).unwrap();
        timeline.schedule(Target::DeviceEvent(0), 5, 1).unwrap();
        timeline.schedule(Target::DeviceEvent(0), 5, 2).unwrap();
        timeline.schedule(Target::DeviceEvent(0), 5, 3).unwrap();
        let events = timeline.device_events_through(5);
        assert_eq!(events.len(), 3);
        timeline.cancel_known_event(events[1]);
        timeline.cancel_known_event(events[1]);

        let mut restored = Timeline::restore(&timeline.save()).unwrap();
        assert!(restored.advance_waiting(true, None).unwrap());
        assert_eq!(restored.pop_due(), Some(events[0]));
        assert_eq!(restored.pop_due(), Some(events[2]));
        assert_eq!(restored.pop_due(), None);
        assert_eq!(restored.next_event().unwrap().at, 12);
    }
    #[test]
    fn fractional_clock_is_invariant_under_batching_and_checkpoint_splits() {
        for (n, d) in [(1, 1), (24, 1), (37, 11), (1 << 32, (1 << 32) - 1)] {
            let rate = Ratio::new(n, d).unwrap();
            let mut bulk = Timeline::new(rate, 1).unwrap();
            let mut single = Timeline::new(rate, 1).unwrap();
            bulk.advance_instructions(1057).unwrap();
            for _ in 0..1057 {
                single.advance_instructions(1).unwrap();
            }
            assert_eq!(bulk.save(), single.save());
            let mut split = Timeline::new(rate, 1).unwrap();
            split.advance_instructions(213).unwrap();
            let mut restored = Timeline::restore(&split.save()).unwrap();
            restored.advance_instructions(844).unwrap();
            assert_eq!(restored.save(), bulk.save());
        }
    }
    #[test]
    fn equal_tick_deadlines_keep_insertion_order_across_restore() {
        let mut t = Timeline::new(Ratio::new(7, 2).unwrap(), 1).unwrap();
        t.schedule(Target::DeviceEvent(9), 5, 3).unwrap();
        t.schedule(Target::DeviceEvent(2), 5, 9).unwrap();
        t.schedule(Target::DeviceEvent(8), 4, 1).unwrap();
        let before = t.save();
        assert_eq!(t.save(), before);
        assert_eq!(t.next_event().unwrap().at, 4);
        assert!(t.advance_waiting(false, None).is_err());
        assert_eq!(t.save(), before);
        assert!(t.advance_waiting(true, None).unwrap());
        assert_eq!(t.now(), 4);
        assert_eq!(t.pop_due().unwrap().target, Target::DeviceEvent(8));
        assert!(t.pop_due().is_none());
        let mut restored = Timeline::restore(&t.save()).unwrap();
        restored.advance_waiting(true, None).unwrap();
        assert_eq!(restored.pop_due().unwrap().target, Target::DeviceEvent(9));
        assert_eq!(restored.pop_due().unwrap().target, Target::DeviceEvent(2));
        assert_eq!(restored.pop_due(), None);
        assert!(!restored.advance_waiting(true, None).unwrap());
    }
    #[test]
    fn busy_processors_advance_time_in_parallel_and_waiting_ones_consume_none() {
        let rate = Ratio::new(24, 1).unwrap();
        let both = |_| true;
        // Two busy processors interleaved in slices take the time of one.
        let mut t = Timeline::new(rate, 2).unwrap();
        for _ in 0..10 {
            t.advance_processor(0, 1000, both).unwrap();
            assert_eq!(t.lags(), [0, 1000]);
            t.advance_processor(1, 1000, both).unwrap();
            assert_eq!(t.lags(), [0, 0]);
        }
        assert_eq!((t.now(), t.phase()), (416, 16));
        // A lone busy processor times exactly as the frontier alone, whether
        // its peer is parked or waiting.
        let mut lone = Timeline::new(rate, 2).unwrap();
        let mut frontier = Timeline::new(rate, 1).unwrap();
        for entries in [1, 23, 1000, 7] {
            lone.advance_processor(0, entries, |core| core == 0)
                .unwrap();
            frontier.advance_instructions(entries).unwrap();
            assert_eq!(
                (lone.now(), lone.phase()),
                (frontier.now(), frontier.phase())
            );
            assert_eq!(lone.lags(), [0, 0]);
        }
        // A lagging processor's own clock trails the frontier; when it stops
        // it idles at the frontier and its clock moves forward to it.
        let mut t = Timeline::new(rate, 2).unwrap();
        t.advance_processor(0, 480, both).unwrap();
        t.advance_processor(1, 228, both).unwrap();
        assert_eq!((t.now(), t.lags()), (20, &[0, 252][..]));
        let clock = t.processor_clock(1).unwrap();
        assert_eq!((clock.now, clock.phase), (9, 12));
        t.park(|core| core == 0);
        assert_eq!(t.lags(), [0, 0]);
        assert_eq!(t.processor_clock(1).unwrap().now, 20);
    }
    #[test]
    fn a_device_access_moves_a_lagging_processor_to_the_frontier() {
        let rate = Ratio::new(1, 1).unwrap();
        let both = |_| true;
        // GFX 50R: core 1 ran a slice ahead; core 0 writes a one-tick flash
        // command, then issues the next one 140 entries later.
        let mut t = Timeline::new(rate, 2).unwrap();
        t.advance_processor(1, 1000, both).unwrap();
        assert_eq!((t.now(), t.lags()), (1000, &[1000, 0][..]));
        t.synchronize(0).unwrap();
        let due = t.now() + 1;
        t.advance_processor(0, 140, both).unwrap();
        assert!(t.now() >= due);
        assert_eq!(t.lags(), [0, 140]);
        assert!(t.synchronize(2).is_err());
    }
    #[test]
    fn processor_budgets_stop_the_frontier_at_deadlines_and_caps() {
        let both = |_| true;
        let mut t = Timeline::new(Ratio::new(24, 1).unwrap(), 2).unwrap();
        t.schedule(Target::DeviceEvent(0), 10, 1).unwrap();
        assert_eq!(t.processor_budget(0, u64::MAX, None).unwrap(), 240);
        assert_eq!(t.processor_budget(0, u64::MAX, Some(5)).unwrap(), 120);
        t.advance_processor(0, 200, both).unwrap();
        assert_eq!(t.processor_budget(0, u64::MAX, None).unwrap(), 40);
        // The lagging peer catches up, then may reach the same deadline.
        assert_eq!(t.processor_budget(1, u64::MAX, None).unwrap(), 240);
        assert_eq!(t.processor_budget(1, 100, None).unwrap(), 100);
        assert!(t.advance_processor(1, 265, both).is_err());
        t.advance_processor(1, 240, both).unwrap();
        assert_eq!((t.now(), t.lags()), (10, &[40, 0][..]));
        assert!(t.pop_due().is_some());
        t.advance_waiting(true, Some(22)).unwrap();
        assert_eq!((t.now(), t.lags()), (22, &[0, 0][..]));
        let restored = Timeline::restore(&t.save()).unwrap();
        assert_eq!(restored.save(), t.save());
    }
    #[test]
    fn budgets_preserve_phase_and_do_not_hide_late_events() {
        assert!(Timeline::new(Ratio::new(1, 2).unwrap(), 1).is_err());
        let mut t = Timeline::new(Ratio::new(7, 2).unwrap(), 1).unwrap();
        t.advance_instructions(2).unwrap();
        assert_eq!((t.now(), t.phase()), (0, 4));
        t.schedule(Target::DeviceEvent(0), 3, 1).unwrap();
        let budget = t.budget(100).unwrap();
        assert_eq!(budget, 9);
        t.advance_instructions(budget).unwrap();
        assert_eq!(t.now(), 3);
        assert_eq!(t.budget(100).unwrap(), 0);
        assert!(t.pop_due().is_some());
        assert!(t.schedule(Target::DeviceEvent(0), 2, 0).is_err());
        t.schedule(Target::DeviceEvent(0), 4, 0).unwrap();
        let before = t.save();
        assert!(t.advance_instructions(100).is_err());
        assert_eq!(t.save(), before);
        let mut overflow = before;
        overflow["now"] = Value::from(u64::MAX);
        overflow["events"] = json!([]);
        let mut overflow = Timeline::restore(&overflow).unwrap();
        let before = overflow.save();
        assert!(overflow.advance_instructions(100).is_err());
        assert_eq!(overflow.save(), before);
    }
    #[test]
    fn narrow_clock_arithmetic_equals_the_wide_form() {
        let values = [
            0u64,
            1,
            2,
            7,
            99,
            1 << 20,
            (1 << 32) - 1,
            1 << 32,
            62_000_000_000,
            (1 << 62) + 5,
            u64::MAX - 1,
            u64::MAX,
        ];
        for (numerator, denominator) in [
            (1u64, 1u64),
            (7, 2),
            (5, 5),
            (1 << 32, 3),
            (1 << 32, 1 << 32),
        ] {
            let ratio = Ratio::new(numerator, denominator).unwrap();
            for phase in [0, numerator / 2, numerator - 1] {
                for &entries in &values {
                    let fraction =
                        u128::from(phase) + u128::from(entries) * u128::from(denominator);
                    assert_eq!(
                        ratio.advance_phase(phase, entries).unwrap(),
                        (
                            fraction / u128::from(numerator),
                            (fraction % u128::from(numerator)) as u64
                        )
                    );
                }
                for &now in &values {
                    for &deadline in &values {
                        let wide = if now >= deadline {
                            0
                        } else {
                            (u128::from(deadline - now) * u128::from(numerator) - u128::from(phase))
                                .div_ceil(u128::from(denominator))
                                .min(u128::from(u64::MAX)) as u64
                        };
                        assert_eq!(ratio.budget(now, phase, deadline).unwrap(), wide);
                    }
                }
                for &now in &values {
                    for &lag in &values {
                        let mut timeline = Timeline::new_at(ratio, 1, now).unwrap();
                        timeline.phase = phase;
                        timeline.lags[0] = lag;
                        let wide = (u128::from(now) * u128::from(numerator) + u128::from(phase))
                            .checked_sub(u128::from(lag) * u128::from(denominator));
                        match (timeline.processor_clock(0), wide) {
                            (Ok(clock), Some(position)) => assert_eq!(
                                (clock.now, clock.phase),
                                (
                                    (position / u128::from(numerator)) as u64,
                                    (position % u128::from(numerator)) as u64
                                )
                            ),
                            (Err(_), None) => (),
                            (clock, wide) => panic!("{:?} against {wide:?}", clock.map(|c| c.now)),
                        }
                    }
                }
            }
        }
    }
}
