//! X-Processor 4 bank of sixteen countdown timers, each with its own interrupt line.
//!
//! Register layout, from the X-T3 5.11 kernel helpers that program it:
//!
//! - `+0x000` enable word: a write changes channel `n` only when bit `n + 16` is
//!   set, and then starts it when bit `n` is set and stops it when clear
//!   (the kernel's start writes `0x10001 << n`, its stop writes
//!   `0x10000 << n`). A read returns the running channels.
//! - `+0x010 + 4n` channel control. Every configuration the kernel's timer
//!   setup writes has bit 16 set, and the kernel tests it before it clears
//!   bits 12..13; this model takes bit 16 as the channel's
//!   counting interrupt mode. The other bits (one-shot bit 4, mode field
//!   12..13, bit 14) are stored and read back, not decoded. The stock boot also
//!   runs channels 2 and 4 with control `0x100d` (bit 16 clear) and a count of
//!   `0x8000_0000`; their counting rate in that configuration is not decoded,
//!   so their count and reload words read back their last write.
//! - `+0x100 + 0x10n` count, `+0x104 + 0x10n` reload, `+0x108`/`+0x10c` two
//!   words the kernel writes as zero (its channel reset writes all four).
//!
//! - External count configuration: the dial reader's setup (through the
//!   kernel's timer setup in mode 1) writes control
//!   `0x100d`: mode field 0..1 = 1 and edge field 2..3 = 3, bit 16 clear. It
//!   loads count and reload `0x8000_0000`, starts the channel, and the dial
//!   poller reads the count as a signed position. A channel declared as a
//!   command dial's counter counts that dial's quadrature edges in this
//!   configuration while running: one count per Gray-code edge, up for the
//!   increasing direction. The edge count per physical detent and the counting
//!   direction are not measured. Any other edge field on a dial channel refuses.
//!
//! A running channel counts board ticks: it expires `count + 1` ticks after it
//! is started or loaded and then every `reload + 1` ticks. The kernel converts
//! microseconds at 54 MHz (`us * 54_000_000 / 1_000_000 - 1`), the
//! board tick rate. On each expiry a channel whose interrupt bit is set pulses
//! its routed line; the distributor latches the edge. The stock interrupt
//! handler stops the channel and calls the callback, so nothing
//! acknowledges the timer itself. That the line is an edge is inferred from
//! the missing acknowledge (the kernel's interrupt rows for these lines use
//! mode 3), not measured.
//!
//! An expiry whose pulse would leave the interrupt controller as it is (a
//! level-configured line that is not pending, or an edge already pending) is
//! no deadline: the channel counts on and its count reads exactly as before,
//! and the board's report of the next guest access to the controller arms the
//! expiry again once a pulse would change it. The bank's lines are its own, so
//! only that access can change the answer.
use crate::interval_timers::Counter;
use fujimod_emulator_devices::parts::encoder_input::{EncoderInput, EncoderQueue};
use fujimod_emulator_devices::{Cx, Device};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::VecDeque;
use std::sync::Arc;

pub const CHANNELS: usize = 16;
const CONTROL: u64 = 0x10;
const COUNTERS: u64 = 0x100;
const INTERRUPT_ENABLE: u32 = 1 << 16;
const MODE: u32 = 0x3;
const EXTERNAL_COUNT: u32 = 0x1;
const EDGES: u32 = 0xc;
fn decoded(control: u32) -> bool {
    control & INTERRUPT_ENABLE != 0
}
fn external_count(control: u32) -> bool {
    control & (INTERRUPT_ENABLE | MODE) == EXTERNAL_COUNT
}
/// Gray-code phases in increasing order.
const GRAY: [u8; 4] = [0, 1, 3, 2];

/// A command dial whose two quadrature phases drive one channel's count inputs.
pub struct DialWiring {
    pub channel: usize,
    pub phase_ticks: u64,
    pub rest_phase: u8,
}

struct Dial {
    channel: usize,
    input: EncoderInput,
    phase: u8,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Channel {
    counter: Counter,
    control: u32,
    extra: [u32; 2],
}

pub struct CountdownTimers {
    base: u64,
    lines: [Option<u32>; CHANNELS],
    channels: [Channel; CHANNELS],
    dials: Vec<Dial>,
    /// Interrupting channels whose pulse the controller last called a no-op.
    /// Their expiries since then pulse nothing; not checkpointed, so a
    /// restored bank pulses its next expiry and asks again.
    quiet: [bool; CHANNELS],
}

impl CountdownTimers {
    /// `routes` pairs a channel with its interrupt line.
    pub fn new(base: u64, routes: &[(usize, u32)], dials: &[DialWiring]) -> Result<Self, String> {
        if base & 0xfff != 0 || base > u32::MAX as u64 - 0x200 {
            return Err("Invalid XP4 countdown timer base".into());
        }
        let mut lines = [None; CHANNELS];
        for &(channel, line) in routes {
            if channel >= CHANNELS || lines[channel].is_some() || !(32..1020).contains(&line) {
                return Err("Invalid XP4 countdown timer route".into());
            }
            lines[channel] = Some(line);
        }
        let mut wired = [false; CHANNELS];
        let dials = dials
            .iter()
            .map(|d| {
                if d.channel >= CHANNELS
                    || wired[d.channel]
                    || d.phase_ticks == 0
                    || d.rest_phase > 3
                {
                    return Err("Invalid XP4 countdown timer dial".to_string());
                }
                wired[d.channel] = true;
                Ok(Dial {
                    channel: d.channel,
                    input: EncoderInput {
                        events: Arc::new(Mutex::new(EncoderQueue {
                            events: VecDeque::with_capacity(64),
                            final_phase: d.rest_phase,
                        })),
                        phase_ticks: d.phase_ticks,
                        rest_phase: d.rest_phase,
                    },
                    phase: d.rest_phase,
                })
            })
            .collect::<Result<_, _>>()?;
        Ok(Self {
            base,
            lines,
            channels: Default::default(),
            dials,
            quiet: [false; CHANNELS],
        })
    }
    /// The edge queue of the dial wired to `channel`, filled by the session.
    pub fn dial_input(&self, channel: usize) -> Option<EncoderInput> {
        self.dials
            .iter()
            .find(|d| d.channel == channel)
            .map(|d| d.input.clone())
    }
    /// Apply the dial edges due by now to their channels' counts.
    fn turn(&mut self, now: u64) {
        for dial in &mut self.dials {
            let mut queue = dial.input.events.lock();
            while let Some(&(at, phase)) = queue.events.front() {
                if at > now {
                    break;
                }
                let position = |p: u8| GRAY.iter().position(|&g| g == p).unwrap_or(0);
                let step: u32 = match (position(phase) + 4 - position(dial.phase)) % 4 {
                    1 => 1,
                    3 => u32::MAX,
                    _ => 0,
                };
                let c = &mut self.channels[dial.channel];
                if c.counter.enabled && external_count(c.control) {
                    c.counter.value = c.counter.value.wrapping_add(step);
                }
                dial.phase = phase;
                queue.events.pop_front();
            }
        }
    }
    /// The register windows this bank owns, as `[start, end)` pairs.
    pub fn windows(&self) -> [(u64, u64); 2] {
        [
            (self.base, self.base + CONTROL + 4 * CHANNELS as u64),
            (
                self.base + COUNTERS,
                self.base + COUNTERS + 0x10 * CHANNELS as u64,
            ),
        ]
    }
    fn interrupting(&self, n: usize) -> bool {
        self.lines[n].is_some() && decoded(self.channels[n].control)
    }
    /// Expire the channels due by now and pulse the lines of those that
    /// interrupt, unless the pulse was a no-op.
    fn expire(&mut self, cx: &mut Cx<'_>) {
        let now = cx.now();
        self.turn(now);
        for n in 0..CHANNELS {
            let fired = self.channels[n].counter.expire(now);
            let Some(line) = self.lines[n].filter(|_| self.interrupting(n)) else {
                self.quiet[n] = false;
                continue;
            };
            if fired && !self.quiet[n] {
                cx.set_irq(line, true);
                cx.set_irq(line, false);
            }
            self.quiet[n] = cx.irq_drive_is_quiet(line);
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SavedTimers {
    base: u64,
    lines: [Option<u32>; CHANNELS],
    channels: [Channel; CHANNELS],
    dials: Vec<SavedDial>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SavedDial {
    channel: usize,
    phase: u8,
    final_phase: u8,
    events: VecDeque<(u64, u8)>,
}

impl CountdownTimers {
    fn validate_state(&self, saved: &SavedTimers) -> Result<(), String> {
        if saved.base != self.base
            || saved.lines != self.lines
            || saved.dials.len() != self.dials.len()
            || saved.channels.iter().any(|channel| {
                (channel.counter.enabled && decoded(channel.control))
                    != channel.counter.next.is_some()
            })
            || saved.dials.iter().zip(&self.dials).any(|(saved, live)| {
                saved.channel != live.channel
                    || saved.phase > 3
                    || saved.final_phase > 3
                    || saved.events.len() > 4096
                    || saved.events.iter().any(|(_, phase)| *phase > 3)
                    || saved
                        .events
                        .iter()
                        .zip(saved.events.iter().skip(1))
                        .any(|(a, b)| a.0 >= b.0)
                    || saved.events.back().map_or(saved.phase, |(_, phase)| *phase)
                        != saved.final_phase
            })
        {
            return Err("Invalid XP4 countdown timer checkpoint".into());
        }
        Ok(())
    }
}

impl Device for CountdownTimers {
    fn future_deadline_is_stable(&self) -> bool {
        true
    }
    fn name(&self) -> &'static str {
        "xp4-countdown-timers"
    }
    fn read(&mut self, cx: &mut Cx<'_>, address: u64, size: u8) -> u64 {
        self.expire(cx);
        let now = cx.now();
        let o = address.wrapping_sub(self.base);
        if size != 4 || o & 3 != 0 {
            cx.unmodeled();
            return 0;
        }
        u64::from(match o {
            0 => self
                .channels
                .iter()
                .enumerate()
                .fold(0, |bits, (n, c)| bits | (u32::from(c.counter.enabled) << n)),
            CONTROL..0x50 => self.channels[((o - CONTROL) / 4) as usize].control,
            COUNTERS..0x200 => {
                let c = &self.channels[((o - COUNTERS) / 0x10) as usize];
                match o & 0xc {
                    0 if decoded(c.control) => c.counter.value(now),
                    0 => c.counter.value,
                    4 => c.counter.reload,
                    8 => c.extra[0],
                    _ => c.extra[1],
                }
            }
            _ => {
                cx.unmodeled();
                0
            }
        })
    }
    fn write(&mut self, cx: &mut Cx<'_>, address: u64, size: u8, value: u64) {
        self.expire(cx);
        let now = cx.now();
        let o = address.wrapping_sub(self.base);
        if size != 4 || o & 3 != 0 {
            cx.unmodeled();
            return;
        }
        let value = value as u32;
        match o {
            0 => {
                for (n, c) in self.channels.iter_mut().enumerate() {
                    if value & (1 << (n + 16)) != 0 {
                        let on = value & (1 << n) != 0;
                        if decoded(c.control) {
                            c.counter.enable(now, on);
                        } else {
                            c.counter.enabled = on;
                        }
                    }
                }
            }
            CONTROL..0x50 => {
                let n = ((o - CONTROL) / 4) as usize;
                if external_count(value)
                    && value & EDGES != EDGES
                    && self.dials.iter().any(|d| d.channel == n)
                {
                    // Only the edge field the dial reader writes is modeled.
                    cx.unmodeled();
                    return;
                }
                let c = &mut self.channels[n];
                if c.counter.enabled && decoded(c.control) != decoded(value) {
                    // Switching a running channel between the counting and the
                    // undecoded configuration has no modeled meaning.
                    cx.unmodeled();
                    return;
                }
                c.control = value;
            }
            COUNTERS..0x200 => {
                let c = &mut self.channels[((o - COUNTERS) / 0x10) as usize];
                match o & 0xc {
                    0 if decoded(c.control) => c.counter.load(now, value),
                    0 => c.counter.value = value,
                    4 => c.counter.reload = value,
                    8 => c.extra[0] = value,
                    _ => c.extra[1] = value,
                }
            }
            _ => cx.unmodeled(),
        }
        for n in 0..CHANNELS {
            self.quiet[n] &= self.interrupting(n);
        }
    }
    fn advance(&mut self, cx: &mut Cx<'_>) {
        self.expire(cx);
    }
    fn event(&mut self, cx: &mut Cx<'_>, _token: u64) {
        self.expire(cx);
    }
    fn observes_interrupt_controller(&self) -> bool {
        self.lines.iter().any(Option::is_some)
    }
    fn interrupt_controller_accessed(&mut self, now: u64, quiet: &dyn Fn(u32) -> bool) -> bool {
        let mut changed = false;
        for n in 0..CHANNELS {
            let Some(line) = self.lines[n].filter(|_| self.interrupting(n)) else {
                continue;
            };
            let quiet = quiet(line);
            if quiet != self.quiet[n] {
                if self.quiet[n] {
                    // The expiries before this access pulsed nothing.
                    self.channels[n].counter.expire(now);
                }
                self.quiet[n] = quiet;
                changed = true;
            }
        }
        changed
    }
    fn next_deadline(&self, now: u64) -> Option<u64> {
        // A restored channel may hold an expiry its no-op pulses passed: due at once.
        (0..CHANNELS)
            .filter(|&n| self.interrupting(n) && !self.quiet[n])
            .filter_map(|n| self.channels[n].counter.next.map(|at| at.max(now)))
            .chain(
                self.dials
                    .iter()
                    .filter_map(|d| d.input.events.lock().events.front().map(|e| e.0)),
            )
            .min()
    }
    fn checkpoint(&self) -> Result<fujimod_emulator_devices::checkpoint::Checkpoint, String> {
        let state = SavedTimers {
            base: self.base,
            lines: self.lines,
            channels: self.channels.clone(),
            dials: self
                .dials
                .iter()
                .map(|dial| {
                    let input = dial.input.events.lock();
                    SavedDial {
                        channel: dial.channel,
                        phase: dial.phase,
                        final_phase: input.final_phase,
                        events: input.events.clone(),
                    }
                })
                .collect(),
        };
        fujimod_emulator_devices::checkpoint::Checkpoint::encode(self.name(), &state)
    }
    fn validate_checkpoint(
        &self,
        data: &fujimod_emulator_devices::checkpoint::Checkpoint,
    ) -> Result<(), String> {
        self.validate_state(&data.decode(self.name())?)
    }
    fn restore_checkpoint(
        &mut self,
        data: &fujimod_emulator_devices::checkpoint::Checkpoint,
    ) -> Result<(), String> {
        let saved: SavedTimers = data.decode(self.name())?;
        self.validate_state(&saved)?;
        self.channels = saved.channels;
        self.quiet = [false; CHANNELS];
        for (dial, saved) in self.dials.iter_mut().zip(saved.dials) {
            dial.phase = saved.phase;
            *dial.input.events.lock() = EncoderQueue {
                events: saved.events,
                final_phase: saved.final_phase,
            };
        }
        Ok(())
    }
    fn save(&self) -> Value {
        let dials: Vec<_> = self
            .dials
            .iter()
            .map(|d| (d.channel, d.phase, d.input.events.lock().events.clone()))
            .collect();
        serde_json::json!({ "base": self.base, "lines": self.lines, "channels": self.channels, "dials": dials })
    }
    fn restore(&mut self, value: &Value) -> Result<(), String> {
        let invalid = || "Invalid XP4 countdown timer checkpoint".to_string();
        if value.get("base").and_then(Value::as_u64) != Some(self.base)
            || value.get("lines") != Some(&serde_json::json!(self.lines))
        {
            return Err(invalid());
        }
        let channels: [Channel; CHANNELS] =
            serde_json::from_value(value.get("channels").cloned().ok_or_else(invalid)?)
                .map_err(|_| invalid())?;
        if channels
            .iter()
            .any(|c| (c.counter.enabled && decoded(c.control)) != c.counter.next.is_some())
        {
            return Err(invalid());
        }
        let dials: Vec<(usize, u8, VecDeque<(u64, u8)>)> =
            serde_json::from_value(value.get("dials").cloned().ok_or_else(invalid)?)
                .map_err(|_| invalid())?;
        if dials.len() != self.dials.len()
            || dials
                .iter()
                .zip(&self.dials)
                .any(|(saved, d)| saved.0 != d.channel || saved.1 > 3)
        {
            return Err(invalid());
        }
        for ((_, phase, events), dial) in dials.into_iter().zip(&mut self.dials) {
            dial.phase = phase;
            let mut queue = dial.input.events.lock();
            queue.final_phase = events.back().map_or(phase, |e| e.1);
            queue.events = events;
        }
        self.channels = channels;
        self.quiet = [false; CHANNELS];
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fujimod_emulator_devices::Host;

    #[derive(Default)]
    struct Lines {
        now: u64,
        edges: Vec<(u32, bool)>,
        /// Lines whose pulse the controller would ignore.
        quiet: Vec<u32>,
    }
    impl Host for Lines {
        fn now(&self) -> u64 {
            self.now
        }
        fn schedule(&mut self, _: usize, _: u64, _: u64) {}
        fn set_irq(&mut self, line: u32, level: bool) {
            self.edges.push((line, level));
        }
        fn irq_drive_is_quiet(&self, line: u32) -> bool {
            self.quiet.contains(&line)
        }
        fn raise_irq(&mut self, _: usize, _: u32) -> Result<(), String> {
            Ok(())
        }
        fn ram_read(&self, _: u64, _: &mut [u8]) -> Result<(), String> {
            Err("no ram".into())
        }
        fn ram_write(&mut self, _: u64, _: &[u8]) -> Result<(), String> {
            Err("no ram".into())
        }
        fn record(&mut self, _: fujimod_emulator_devices::Record) {}
    }
    const BASE: u64 = 0xfff3c000;
    fn write(t: &mut CountdownTimers, host: &mut Lines, offset: u64, value: u32) {
        let mut cx = Cx::new(host, 0, 0, 0);
        t.write(&mut cx, BASE + offset, 4, u64::from(value));
        assert!(cx.refusal().is_none());
    }
    fn read(t: &mut CountdownTimers, host: &mut Lines, offset: u64) -> u32 {
        let mut cx = Cx::new(host, 0, 0, 0);
        let value = t.read(&mut cx, BASE + offset, 4) as u32;
        assert!(cx.refusal().is_none());
        value
    }

    /// The X-T3 kernel's callback timer: 5000 us on channel 6 (0x41eb0 ticks).
    #[test]
    fn a_callback_channel_pulses_its_line_once_per_period_until_stopped() {
        let mut t = CountdownTimers::new(BASE, &[(6, 47)], &[]).unwrap();
        let mut host = Lines {
            now: 1000,
            ..Default::default()
        };
        write(&mut t, &mut host, 0x28, 0x10000);
        write(&mut t, &mut host, 0x160, 270000);
        write(&mut t, &mut host, 0x164, 269999);
        write(&mut t, &mut host, 0x168, 0);
        write(&mut t, &mut host, 0x16c, 0);
        assert_eq!(t.next_deadline(1000), None);
        write(&mut t, &mut host, 0, 0x10001 << 6);
        assert_eq!(read(&mut t, &mut host, 0), 1 << 6);
        assert_eq!(t.next_deadline(1000), Some(1000 + 270001));
        host.now = 1000 + 270000;
        t.advance(&mut Cx::new(&mut host, 0, 0, 0));
        assert!(host.edges.is_empty());
        assert_eq!(read(&mut t, &mut host, 0x160), 0);
        host.now += 1;
        t.advance(&mut Cx::new(&mut host, 0, 0, 0));
        assert_eq!(host.edges, vec![(47, true), (47, false)]);
        assert_eq!(t.next_deadline(host.now), Some(host.now + 270000));
        let saved = t.save();
        // The stock handler stops the channel; nothing else acknowledges it.
        write(&mut t, &mut host, 0, 0x10000 << 6);
        assert_eq!(read(&mut t, &mut host, 0), 0);
        assert_eq!(t.next_deadline(host.now), None);
        let mut resumed = CountdownTimers::new(BASE, &[(6, 47)], &[]).unwrap();
        resumed.restore(&saved).unwrap();
        assert_eq!(resumed.next_deadline(host.now), Some(host.now + 270000));
        assert!(
            CountdownTimers::new(BASE, &[(6, 48)], &[])
                .unwrap()
                .restore(&saved)
                .is_err()
        );
    }

    /// Channel 7 of the stock boot: reload 49 on a line nothing listens to.
    #[test]
    fn a_channel_whose_pulse_is_a_no_op_waits_for_the_controller_and_counts_exactly() {
        let start = |t: &mut CountdownTimers, host: &mut Lines| {
            write(t, host, 0x2c, 0x19000);
            write(t, host, 0x170, 49);
            write(t, host, 0x174, 49);
            write(t, host, 0, 0x10001 << 7);
        };
        // The eager bank takes every deadline; the lazy one sees a no-op pulse.
        let mut eager = CountdownTimers::new(BASE, &[(7, 48)], &[]).unwrap();
        let mut lazy = CountdownTimers::new(BASE, &[(7, 48)], &[]).unwrap();
        let mut loud = Lines {
            now: 1000,
            ..Default::default()
        };
        let mut host = Lines {
            now: 1000,
            quiet: vec![48],
            ..Default::default()
        };
        start(&mut eager, &mut loud);
        start(&mut lazy, &mut host);
        assert!(lazy.observes_interrupt_controller());
        assert!(
            !CountdownTimers::new(BASE, &[], &[])
                .unwrap()
                .observes_interrupt_controller()
        );
        assert_eq!(eager.next_deadline(1000), Some(1050));
        assert_eq!(lazy.next_deadline(1000), None);
        let run_to = |eager: &mut CountdownTimers, loud: &mut Lines, end: u64| {
            while let Some(at) = eager.next_deadline(loud.now).filter(|&at| at <= end) {
                loud.now = at;
                eager.advance(&mut Cx::new(loud, 0, 0, 0));
            }
            loud.now = end;
        };
        for tick in [1003, 1049, 1050, 1051, 1377, 2000, 2049] {
            run_to(&mut eager, &mut loud, tick);
            host.now = tick;
            assert_eq!(
                read(&mut lazy, &mut host, 0x170),
                read(&mut eager, &mut loud, 0x170)
            );
            assert_eq!(lazy.next_deadline(tick), None);
        }
        assert_eq!(loud.edges.len(), 2 * 20);
        assert!(host.edges.is_empty());
        // A controller change mid-period arms the next expiry, at the eager tick.
        run_to(&mut eager, &mut loud, 2120);
        host.quiet.clear();
        assert!(lazy.interrupt_controller_accessed(2120, &|_| false));
        assert!(!lazy.interrupt_controller_accessed(2120, &|_| false));
        assert_eq!(lazy.next_deadline(2120), Some(2150));
        assert_eq!(eager.next_deadline(2120), Some(2150));
        run_to(&mut eager, &mut loud, 2150);
        host.now = 2150;
        lazy.advance(&mut Cx::new(&mut host, 0, 0, 0));
        assert_eq!(host.edges, vec![(48, true), (48, false)]);
        assert_eq!(lazy.next_deadline(2150), Some(2200));
        // Quiet again, then loud at an expiry tick: that expiry was the old state's.
        assert!(lazy.interrupt_controller_accessed(2160, &|line| line == 48));
        assert_eq!(lazy.next_deadline(2160), None);
        run_to(&mut eager, &mut loud, 2200);
        assert!(lazy.interrupt_controller_accessed(2200, &|_| false));
        assert_eq!(lazy.next_deadline(2200), Some(2250));
        assert_eq!(host.edges.len(), 2);
        // A checkpoint keeps the missed expiry; the restored bank pulses it at once.
        assert!(lazy.interrupt_controller_accessed(2210, &|line| line == 48));
        let saved = lazy.checkpoint().unwrap();
        let mut resumed = CountdownTimers::new(BASE, &[(7, 48)], &[]).unwrap();
        resumed.restore_checkpoint(&saved).unwrap();
        assert_eq!(resumed.checkpoint().unwrap().state(), saved.state());
        assert_eq!(resumed.next_deadline(2390), Some(2390));
        run_to(&mut eager, &mut loud, 2390);
        host.now = 2390;
        host.quiet = vec![48];
        resumed.advance(&mut Cx::new(&mut host, 0, 0, 0));
        assert_eq!(host.edges.len(), 4);
        assert_eq!(resumed.next_deadline(2390), None);
        assert_eq!(
            read(&mut resumed, &mut host, 0x170),
            read(&mut eager, &mut loud, 0x170)
        );
    }

    #[test]
    fn a_channel_in_the_undecoded_configuration_keeps_its_last_writes() {
        let mut t = CountdownTimers::new(BASE, &[(4, 45)], &[]).unwrap();
        let mut host = Lines::default();
        write(&mut t, &mut host, 0x20, 0x100d);
        write(&mut t, &mut host, 0x140, 0x8000_0000);
        write(&mut t, &mut host, 0x144, 0x8000_0000);
        write(&mut t, &mut host, 0, 0x100010);
        assert_eq!(read(&mut t, &mut host, 0x20), 0x100d);
        assert_eq!(t.next_deadline(0), None);
        host.now = 100;
        assert_eq!(read(&mut t, &mut host, 0), 1 << 4);
        assert_eq!(read(&mut t, &mut host, 0x140), 0x8000_0000);
        assert!(host.edges.is_empty());
        let mut cx = Cx::new(&mut host, 0, 0, 0);
        t.write(&mut cx, BASE + 0x20, 4, 0x10000);
        assert!(cx.refusal().is_some());
    }

    /// The X-T3 rear dial reader: channel 2, control 0x100d, count 0x8000_0000.
    #[test]
    fn a_dial_channel_counts_quadrature_edges_while_running_in_the_external_count_configuration() {
        let dial = DialWiring {
            channel: 2,
            phase_ticks: 10,
            rest_phase: 0,
        };
        let mut t = CountdownTimers::new(BASE, &[(2, 43)], &[dial]).unwrap();
        let input = t.dial_input(2).unwrap();
        assert!(t.dial_input(4).is_none());
        let mut host = Lines {
            now: 100,
            ..Default::default()
        };
        // Edges before the reader configures the channel move the pads but count nothing.
        input.queue_edges(100, 1).unwrap();
        assert_eq!(t.next_deadline(100), Some(110));
        host.now = 110;
        t.advance(&mut Cx::new(&mut host, 0, 0, 0));
        assert_eq!(t.next_deadline(110), None);
        write(&mut t, &mut host, 0x18, 0x100d);
        write(&mut t, &mut host, 0x120, 0x8000_0000);
        write(&mut t, &mut host, 0x124, 0x8000_0000);
        write(&mut t, &mut host, 0, 0x40004);
        assert_eq!(read(&mut t, &mut host, 0x120), 0x8000_0000);
        input.queue_edges(110, 3).unwrap();
        host.now = 125;
        assert_eq!(read(&mut t, &mut host, 0x120), 0x8000_0001);
        host.now = 140;
        assert_eq!(read(&mut t, &mut host, 0x120), 0x8000_0003);
        input.queue_edges(140, -2).unwrap();
        let saved = t.save();
        let mut resumed = CountdownTimers::new(
            BASE,
            &[(2, 43)],
            &[DialWiring {
                channel: 2,
                phase_ticks: 10,
                rest_phase: 0,
            }],
        )
        .unwrap();
        resumed.restore(&saved).unwrap();
        assert_eq!(resumed.next_deadline(140), Some(150));
        host.now = 160;
        assert_eq!(read(&mut resumed, &mut host, 0x120), 0x8000_0001);
        // No interrupt: the reader polls the count.
        assert!(host.edges.is_empty());
        // Stopped, the count holds.
        write(&mut resumed, &mut host, 0, 0x40000);
        resumed.dial_input(2).unwrap().queue_edges(160, 1).unwrap();
        host.now = 200;
        assert_eq!(read(&mut resumed, &mut host, 0x120), 0x8000_0001);
        // A dial channel with an edge field other than the reader's refuses.
        let mut cx = Cx::new(&mut host, 0, 0, 0);
        resumed.write(&mut cx, BASE + 0x18, 4, 0x1005);
        assert!(cx.refusal().is_some());
        assert!(
            CountdownTimers::new(
                BASE,
                &[],
                &[DialWiring {
                    channel: 16,
                    phase_ticks: 1,
                    rest_phase: 0
                }]
            )
            .is_err()
        );
        assert!(
            CountdownTimers::new(
                BASE,
                &[],
                &[DialWiring {
                    channel: 2,
                    phase_ticks: 0,
                    rest_phase: 0
                }]
            )
            .is_err()
        );
        assert!(
            CountdownTimers::new(BASE, &[(2, 43)], &[])
                .unwrap()
                .restore(&saved)
                .is_err()
        );
    }

    #[test]
    fn words_outside_the_bank_and_bad_routes_are_refused() {
        let mut t = CountdownTimers::new(BASE, &[], &[]).unwrap();
        let mut host = Lines::default();
        let mut cx = Cx::new(&mut host, 0, 0, 0);
        t.read(&mut cx, BASE + 0x80, 4);
        assert!(cx.refusal().is_some());
        let mut cx = Cx::new(&mut host, 0, 0, 0);
        t.write(&mut cx, BASE + 0x161, 1, 0);
        assert!(cx.refusal().is_some());
        assert!(CountdownTimers::new(BASE, &[(16, 47)], &[]).is_err());
        assert!(CountdownTimers::new(BASE, &[(1, 47), (1, 48)], &[]).is_err());
        assert_eq!(
            CountdownTimers::new(BASE, &[], &[]).unwrap().windows(),
            [(BASE, BASE + 0x50), (BASE + 0x100, BASE + 0x200)]
        );
    }
}
