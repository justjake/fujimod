//! Turn pacing shared by processors that run one epoch concurrently.
//!
//! Each member publishes its own epoch progress as it runs. A member at its
//! turn limit extends the turn itself, up to one quantum past the slowest
//! member and never past the epoch limit, so it keeps running without a
//! round trip to the owner. A member stopped for a callback keeps holding
//! the others back by its last progress.
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

pub struct TurnPacing {
    limit: AtomicU64,
    quantum: u64,
    progress: Box<[AtomicU64]>,
}

impl TurnPacing {
    /// Members start at the given epoch progress.
    pub fn new(progress: &[u64], limit: u64, quantum: u64) -> Arc<Self> {
        Arc::new(Self {
            limit: AtomicU64::new(limit),
            quantum,
            progress: progress.iter().map(|&p| AtomicU64::new(p)).collect(),
        })
    }
    /// Lower the epoch limit; members observe it at their next extension.
    pub fn restrict(&self, limit: u64) {
        self.limit.fetch_min(limit, Ordering::AcqRel);
    }
    /// Record that `member` has reached `progress`. Progress never moves back.
    pub fn publish(&self, member: usize, progress: u64) {
        self.progress[member].fetch_max(progress, Ordering::AcqRel);
    }
    /// The furthest epoch progress `member` may reach now: one quantum past
    /// the slowest member (itself included) and within the epoch.
    pub fn bound(&self, member: usize) -> u64 {
        let slowest = self
            .progress
            .iter()
            .map(|p| p.load(Ordering::Acquire))
            .min()
            .unwrap_or_else(|| self.progress[member].load(Ordering::Acquire));
        self.limit
            .load(Ordering::Acquire)
            .min(slowest.saturating_add(self.quantum))
    }
    pub fn quantum(&self) -> u64 {
        self.quantum
    }
}

/// One member's place in a paced cohort for the run it is about to start.
/// `base` is the member's epoch progress at the start of the run; the run's
/// own progress counts from zero.
#[derive(Clone)]
pub struct PacedTurn {
    pub pacing: Arc<TurnPacing>,
    pub member: usize,
    pub base: u64,
}

impl PacedTurn {
    /// Publish the run's progress and return the run limit it may extend to,
    /// at most one quantum beyond `progress`.
    pub fn extend(&self, progress: u64) -> u64 {
        let at = self.base.saturating_add(progress);
        self.pacing.publish(self.member, at);
        let bound = self
            .pacing
            .bound(self.member)
            .min(at.saturating_add(self.pacing.quantum));
        bound.saturating_sub(self.base)
    }
    pub fn publish(&self, progress: u64) {
        self.pacing
            .publish(self.member, self.base.saturating_add(progress));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_member_extends_to_one_quantum_past_the_slowest_within_the_epoch() {
        let pacing = TurnPacing::new(&[0, 0], 10_000, 1000);
        let fast = PacedTurn {
            pacing: pacing.clone(),
            member: 0,
            base: 0,
        };
        assert_eq!(fast.extend(1000), 1000);
        pacing.publish(1, 600);
        assert_eq!(fast.extend(1000), 1600);
        pacing.publish(1, 9_500);
        // At most one quantum past its own progress per extension.
        assert_eq!(fast.extend(1600), 2600);
        pacing.restrict(2000);
        assert_eq!(fast.extend(1600), 2000);
    }

    #[test]
    fn a_later_run_counts_from_its_base() {
        let pacing = TurnPacing::new(&[3000, 2500], 10_000, 1000);
        let turn = PacedTurn {
            pacing: pacing.clone(),
            member: 0,
            base: 3000,
        };
        // Slowest is 2500: the bound is 3500, 500 into this run.
        assert_eq!(turn.extend(0), 500);
        pacing.publish(1, 4000);
        assert_eq!(turn.extend(500), 1500);
    }
}
