//! Host observations of a board run. None of these counters enter a checkpoint
//! or participate in processor or peripheral scheduling.
use serde::Serialize;
use std::{
    num::NonZeroU64,
    time::{Duration, Instant},
};

/// Wall time counts scheduler calls, including their device work, and excludes
/// time the caller spends paused between calls.
#[derive(Debug, Serialize)]
pub struct RunReport {
    pub wall_seconds: f64,
    pub guest_ticks: u64,
    pub guest_seconds: Option<f64>,
    pub wall_seconds_per_guest_second: Option<f64>,
    pub instructions_by_core: Vec<u64>,
    pub powered_off: bool,
    pub instructions_per_guest_second_by_core: Option<Vec<f64>>,
    pub first_frame: Option<BootMilestone>,
    pub shooting_screen: Option<BootMilestone>,
    /// Ranked by estimated service time, with one sample per 1,024 accesses
    /// to each device on each service path.
    pub devices: Vec<DeviceCost>,
}

#[derive(Debug, Serialize)]
pub struct BootMilestone {
    pub guest_ticks: u64,
    pub guest_seconds: Option<f64>,
    pub wall_seconds: f64,
}

#[derive(Debug, Serialize)]
pub struct DeviceCost {
    /// Local bus index. Domain devices are identified by domain and index.
    pub device: usize,
    pub domain: Option<String>,
    pub kind: &'static str,
    pub base: Option<u64>,
    pub accesses: u64,
    pub samples: u64,
    pub sampled_service_ns: u64,
    pub estimated_service_ns: u64,
}

#[derive(Default)]
pub(super) struct Timing {
    tick_rate: Option<NonZeroU64>,
    elapsed: Elapsed,
    active: Option<(u64, Instant)>,
    before: Vec<u64>,
    instructions: Vec<u64>,
    first_frame: Option<Elapsed>,
    shooting_screen: Option<Elapsed>,
}

#[derive(Clone, Copy, Default)]
struct Elapsed {
    guest_ticks: u64,
    wall: Duration,
}

impl Elapsed {
    fn guest_seconds(self, rate: Option<NonZeroU64>) -> Option<f64> {
        rate.map(|hz| self.guest_ticks as f64 / hz.get() as f64)
    }

    fn milestone(self, rate: Option<NonZeroU64>) -> BootMilestone {
        BootMilestone {
            guest_ticks: self.guest_ticks,
            guest_seconds: self.guest_seconds(rate),
            wall_seconds: self.wall.as_secs_f64(),
        }
    }
}

impl Timing {
    pub(super) fn set_tick_rate(&mut self, rate: NonZeroU64) {
        self.tick_rate = Some(rate);
    }

    pub(super) fn begin(&mut self, tick: u64, instructions: &[u64]) {
        self.before.clear();
        self.before.extend_from_slice(instructions);
        self.instructions.resize(instructions.len(), 0);
        self.active = Some((tick, Instant::now()));
    }

    fn elapsed(&self, tick: u64) -> Elapsed {
        if let Some((start, wall)) = self.active {
            Elapsed {
                guest_ticks: self
                    .elapsed
                    .guest_ticks
                    .saturating_add(tick.saturating_sub(start)),
                wall: self.elapsed.wall + wall.elapsed(),
            }
        } else {
            self.elapsed
        }
    }

    pub(super) fn end(&mut self, tick: u64, instructions: &[u64]) {
        self.elapsed = self.elapsed(tick);
        self.active = None;
        for ((total, old), new) in self
            .instructions
            .iter_mut()
            .zip(&self.before)
            .zip(instructions)
        {
            *total = total.saturating_add(new.saturating_sub(*old));
        }
    }

    pub(super) fn first_frame(&mut self, tick: u64) {
        if self.first_frame.is_none() {
            self.first_frame = Some(self.elapsed(tick));
        }
    }

    pub(super) fn shooting_screen(&mut self, tick: u64) {
        if self.shooting_screen.is_none() {
            self.shooting_screen = Some(self.elapsed(tick));
        }
    }

    pub(super) fn report(
        &self,
        mut devices: Vec<DeviceCost>,
        core_count: usize,
        powered_off: bool,
    ) -> RunReport {
        devices.sort_by_key(|device| std::cmp::Reverse(device.estimated_service_ns));
        let guest_seconds = self.elapsed.guest_seconds(self.tick_rate);
        let positive_guest_seconds = guest_seconds.filter(|seconds| *seconds > 0.0);
        let wall_seconds = self.elapsed.wall.as_secs_f64();
        let mut instructions = self.instructions.clone();
        instructions.resize(core_count, 0);
        RunReport {
            wall_seconds,
            guest_ticks: self.elapsed.guest_ticks,
            guest_seconds,
            wall_seconds_per_guest_second: positive_guest_seconds.map(|guest| wall_seconds / guest),
            instructions_per_guest_second_by_core: positive_guest_seconds.map(|guest| {
                instructions
                    .iter()
                    .map(|&count| count as f64 / guest)
                    .collect()
            }),
            instructions_by_core: instructions,
            powered_off,
            first_frame: self.first_frame.map(|at| at.milestone(self.tick_rate)),
            shooting_screen: self.shooting_screen.map(|at| at.milestone(self.tick_rate)),
            devices,
        }
    }
}

const SAMPLE_EVERY: u64 = 1024;

#[derive(Clone, Copy, Default)]
pub(super) struct AccessCost {
    accesses: u64,
    samples: u64,
    sampled_service_ns: u64,
}

impl AccessCost {
    #[inline]
    pub(super) fn begin(&mut self, enabled: bool) -> Option<Instant> {
        if !enabled {
            return None;
        }
        let sample = self.accesses.is_multiple_of(SAMPLE_EVERY);
        self.accesses += 1;
        sample.then(Instant::now)
    }

    #[inline]
    pub(super) fn end(&mut self, start: Option<Instant>) {
        if let Some(start) = start {
            self.samples += 1;
            self.sampled_service_ns +=
                u64::try_from(start.elapsed().as_nanos()).unwrap_or(u64::MAX);
        }
    }

    #[cfg(not(target_os = "emscripten"))]
    pub(super) fn merge(&mut self, other: Self) {
        self.accesses += other.accesses;
        self.samples += other.samples;
        self.sampled_service_ns += other.sampled_service_ns;
    }

    pub(super) fn report(
        self,
        device: usize,
        domain: Option<&str>,
        kind: &'static str,
        base: Option<u64>,
    ) -> Option<DeviceCost> {
        if self.accesses == 0 {
            return None;
        }
        let estimate = u128::from(self.sampled_service_ns) * u128::from(self.accesses)
            / u128::from(self.samples.max(1));
        Some(DeviceCost {
            device,
            domain: domain.map(str::to_owned),
            kind,
            base,
            accesses: self.accesses,
            samples: self.samples,
            sampled_service_ns: self.sampled_service_ns,
            estimated_service_ns: u64::try_from(estimate).unwrap_or(u64::MAX),
        })
    }
}

#[cfg(not(target_os = "emscripten"))]
pub(super) struct AccessSample<'a> {
    cost: &'a mut AccessCost,
    start: Option<Instant>,
}

#[cfg(not(target_os = "emscripten"))]
impl<'a> AccessSample<'a> {
    #[inline]
    pub(super) fn new(cost: &'a mut AccessCost, enabled: bool) -> Self {
        let start = cost.begin(enabled);
        Self { cost, start }
    }
}

#[cfg(not(target_os = "emscripten"))]
impl Drop for AccessSample<'_> {
    #[inline]
    fn drop(&mut self) {
        self.cost.end(self.start);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn run_timing_counts_slices_and_preserves_the_first_milestones() {
        let mut timing = Timing::default();
        timing.set_tick_rate(NonZeroU64::new(10).unwrap());
        timing.begin(100, &[80, 40]);
        timing.first_frame(105);
        timing.end(110, &[100, 50]);
        timing.begin(200, &[160, 90]);
        timing.first_frame(201);
        timing.shooting_screen(209);
        timing.end(210, &[180, 100]);
        let report = timing.report(vec![], 2, false);
        assert_eq!(report.guest_seconds, Some(2.0));
        assert_eq!(report.instructions_by_core, [40, 20]);
        assert_eq!(
            report.instructions_per_guest_second_by_core,
            Some(vec![20.0, 10.0])
        );
        let first_frame = report.first_frame.unwrap();
        let shooting = report.shooting_screen.unwrap();
        assert_eq!(first_frame.guest_seconds, Some(0.5));
        assert_eq!(shooting.guest_seconds, Some(1.9));
        assert!(first_frame.wall_seconds <= shooting.wall_seconds);
        assert!(shooting.wall_seconds <= report.wall_seconds);
    }

    #[test]
    fn device_sampling_includes_the_first_access_and_every_1024_after() {
        let mut cost = AccessCost::default();
        for enabled in [false, true] {
            for _ in 0..2049 {
                let start = cost.begin(enabled);
                cost.end(start);
            }
        }
        let report = cost.report(1, Some("camera"), "timer", None).unwrap();
        assert_eq!(report.accesses, 2049);
        assert_eq!(report.samples, 3);
    }
}
