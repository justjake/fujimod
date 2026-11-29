//! Turn bounds that concurrently running cores apply themselves.
//!
//! The owner of an interactive segment bounds each core to one quantum past
//! the slowest member of its cohort. A core that reaches its bound and waits
//! for the owner to start its next turn idles while its peers run on, which
//! firmware flag rendezvous do not survive. With a cohort, a core at its
//! bound raises its own limit as soon as the slowest member has moved.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

struct Shared {
    /// Each member's progress within the epoch, in the epoch's units.
    progress: Box<[AtomicU64]>,
    /// No member's progress passes this. The owner lowers it when an
    /// earlier event shortens the epoch.
    limit: AtomicU64,
    quantum: u64,
}

/// The progress of every core in one segment.
#[derive(Clone)]
pub struct Cohort(Arc<Shared>);

impl Cohort {
    /// `progress` is each member's epoch progress when the segment starts.
    pub fn new(progress: &[u64], limit: u64, quantum: u64) -> Self {
        Self(Arc::new(Shared {
            progress: progress.iter().map(|&p| AtomicU64::new(p)).collect(),
            limit: AtomicU64::new(limit),
            quantum,
        }))
    }
    /// Lower the epoch limit; a higher value is ignored.
    pub fn lower_limit(&self, limit: u64) {
        self.0.limit.fetch_min(limit, Ordering::AcqRel);
    }
    pub fn members(&self) -> usize {
        self.0.progress.len()
    }
    /// Publish one member's epoch progress. Progress never moves backward.
    pub fn publish(&self, member: usize, progress: u64) {
        if let Some(slot) = self.0.progress.get(member) {
            slot.fetch_max(progress, Ordering::Release);
        }
    }
    pub fn progress(&self, member: usize) -> u64 {
        self.0
            .progress
            .get(member)
            .map_or(0, |slot| slot.load(Ordering::Acquire))
    }
    /// The furthest epoch progress `member` may reach now: one quantum past
    /// the slowest member, within the epoch limit.
    pub fn bound(&self, member: usize) -> u64 {
        let slowest = self
            .0
            .progress
            .iter()
            .map(|slot| slot.load(Ordering::Acquire))
            .min()
            .unwrap_or_else(|| self.progress(member));
        self.0
            .limit
            .load(Ordering::Acquire)
            .min(slowest.saturating_add(self.0.quantum))
    }
}

/// One core's place in a cohort for its next run: its member index and its
/// epoch progress when the run starts.
#[derive(Clone)]
pub struct Seat {
    pub cohort: Cohort,
    pub member: usize,
    pub base: u64,
}

impl Seat {
    /// Publish this run's progress.
    pub fn publish(&self, run_progress: u64) {
        self.cohort
            .publish(self.member, self.base.saturating_add(run_progress));
    }
    /// The furthest run progress the cohort allows now.
    pub fn run_bound(&self) -> u64 {
        self.cohort.bound(self.member).saturating_sub(self.base)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_member_may_run_one_quantum_past_the_slowest_within_the_limit() {
        let cohort = Cohort::new(&[0, 0, 0], 10_000, 1000);
        let seat = Seat {
            cohort: cohort.clone(),
            member: 0,
            base: 0,
        };
        assert_eq!(seat.run_bound(), 1000);
        seat.publish(1000);
        // Members 1 and 2 have not moved.
        assert_eq!(seat.run_bound(), 1000);
        cohort.publish(1, 700);
        cohort.publish(2, 900);
        assert_eq!(seat.run_bound(), 1700);
        // The member itself counts as the slowest.
        cohort.publish(1, 9500);
        cohort.publish(2, 9800);
        assert_eq!(seat.run_bound(), 2000);
        seat.publish(9400);
        assert_eq!(seat.run_bound(), 10_000);
        cohort.lower_limit(9900);
        cohort.lower_limit(20_000);
        assert_eq!(seat.run_bound(), 9900);
        // Progress never moves backward.
        cohort.publish(2, 5);
        assert_eq!(cohort.progress(2), 9800);
    }

    #[test]
    fn a_seat_bounds_its_run_from_its_base() {
        let cohort = Cohort::new(&[4000, 3000], 10_000, 1000);
        let seat = Seat {
            cohort,
            member: 0,
            base: 4000,
        };
        assert_eq!(seat.run_bound(), 0);
        seat.cohort.publish(1, 3500);
        assert_eq!(seat.run_bound(), 500);
    }
}
