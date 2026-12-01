//! A group of CPU workers that execute short, nonoverlapping grants.
use super::RunStart;
use std::cell::Cell;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Default)]
#[repr(align(128))]
pub struct RunCohort {
    // Keep the grant word off the cache line with the Arc's reference counts,
    // which the board and workers update when starting or joining turns.
    // Low bits hold the ready mask. The upper word names the owner plus one.
    // Zero in the upper word represents an idle cohort.
    state: AtomicU64,
}

impl RunCohort {
    pub fn turn(self: &Arc<Self>, core: usize, entries: u64) -> RunTurn {
        assert!(core < u32::BITS as usize && entries != 0);
        RunTurn {
            cohort: self.clone(),
            core: core as u32,
            entries,
            joined: Cell::new(false),
            end: Cell::new(None),
            start: Cell::new(None),
        }
    }

    fn next(ready: u32, previous: u32) -> u64 {
        let after = ready & u32::MAX.checked_shl(previous + 1).unwrap_or(0);
        let next = if after == 0 { ready } else { after };
        let owner = if next == 0 {
            0
        } else {
            next.trailing_zeros() + 1
        };
        (u64::from(owner) << 32) | u64::from(ready)
    }
}

/// One worker's lease for a run. The owner selects the cohort and grant
/// length. Within a grant, native block guards can debit their normal budget.
pub struct RunTurn {
    cohort: Arc<RunCohort>,
    core: u32,
    entries: u64,
    joined: Cell<bool>,
    end: Cell<Option<u64>>,
    start: Cell<Option<Arc<RunStart>>>,
}

impl RunTurn {
    /// Register this worker before releasing its peers to take their first grant.
    pub fn with_start(mut self, start: Arc<RunStart>) -> Self {
        *self.start.get_mut() = Some(start);
        self
    }

    pub fn join(&self) {
        assert!(!self.joined.replace(true));
        self.cohort
            .state
            .fetch_or(1 << self.core, Ordering::Release);
        if let Some(start) = self.start.take() {
            start.arrive();
        }
    }

    fn joined_credit(&self, retired: u64, block_entries: u64) -> u64 {
        let owner = (u64::from(self.core) + 1) << 32;
        if let Some(end) = self.end.get() {
            let remaining = end.saturating_sub(retired);
            if remaining >= block_entries && remaining != 0 {
                return remaining;
            }
            self.finish_credit();
        }

        let state = self.cohort.state.load(Ordering::Acquire);
        if state >> 32 != owner >> 32
            && (state >> 32 != 0
                || self
                    .cohort
                    .state
                    .compare_exchange(state, state | owner, Ordering::AcqRel, Ordering::Acquire)
                    .is_err())
        {
            return 0;
        }
        let grant = self.entries.max(block_entries);
        self.end.set(Some(retired.saturating_add(grant)));
        grant
    }

    pub fn credit(&self, retired: u64, block_entries: u64) -> u64 {
        if !self.joined.get() {
            self.join();
        }
        self.joined_credit(retired, block_entries)
    }

    /// Hand off the current grant when the next block cannot fit.
    #[allow(deprecated)] // AtomicU64::fetch_update is available on the workspace MSRV.
    pub fn finish_credit(&self) {
        if self.end.take().is_none() {
            return;
        }
        self.cohort
            .state
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |state| {
                debug_assert_eq!(state >> 32, u64::from(self.core) + 1);
                Some(RunCohort::next(state as u32, self.core))
            })
            .ok();
    }

    pub fn wait_for_credit(
        &self,
        retired: u64,
        block_entries: u64,
        cancelled: impl Fn() -> bool,
    ) -> u64 {
        let mut spins = 0;
        loop {
            let credit = self.credit(retired, block_entries);
            if credit != 0 || cancelled() {
                return credit;
            }
            if spins == 64 {
                std::thread::yield_now();
                spins = 0;
            }
            spins += 1;
            std::hint::spin_loop();
        }
    }

    /// Use an existing grant if possible. A worker that cannot get a grant
    /// may take itself out of the ready set while running local-only blocks.
    /// An unfinished grant remains exclusive across such a block so a
    /// shared read and write on either side retain their original ordering.
    pub fn local_credit(&self, retired: u64, block_entries: u64) -> u64 {
        if !self.joined.get() {
            return 0;
        }
        let credit = self.joined_credit(retired, block_entries);
        if credit == 0 {
            self.leave();
        }
        credit
    }

    #[allow(deprecated)] // AtomicU64::fetch_update is available on the workspace MSRV.
    fn leave(&self) {
        if !self.joined.replace(false) {
            return;
        }
        self.cohort
            .state
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |state| {
                let ready = state as u32 & !(1 << self.core);
                Some(if state >> 32 == u64::from(self.core) + 1 {
                    RunCohort::next(ready, self.core)
                } else {
                    (state & !u64::from(u32::MAX)) | u64::from(ready)
                })
            })
            .ok();
        self.end.set(None);
    }
}

impl Drop for RunTurn {
    fn drop(&mut self) {
        self.leave();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn synchronized_turns_join_the_cohort_before_they_can_take_credit() {
        use std::sync::mpsc;
        use std::time::Duration;

        let cohort = Arc::new(RunCohort::default());
        let start = Arc::new(RunStart::new(2));
        let first = cohort.turn(0, 8).with_start(start.clone());
        let (entered, result) = mpsc::channel();
        let worker = std::thread::spawn(move || {
            first.join();
            first.leave();
            first.join();
            entered.send(()).unwrap();
        });
        assert!(result.recv_timeout(Duration::from_millis(10)).is_err());
        let second = cohort.turn(1, 8).with_start(start);
        second.join();
        result.recv_timeout(Duration::from_secs(2)).unwrap();
        worker.join().unwrap();
    }

    #[test]
    fn a_grant_passes_before_shortening_a_block_and_on_worker_exit() {
        let group = Arc::new(RunCohort::default());
        let first = group.turn(0, 8);
        let second = group.turn(1, 8);
        first.join();
        second.join();
        assert_eq!(first.credit(0, 4), 8);
        assert_eq!(second.credit(0, 4), 0);
        assert_eq!(first.credit(4, 6), 0);
        assert_eq!(second.credit(0, 20), 20);
        assert_eq!(first.credit(4, 6), 0);
        drop(second);
        assert_eq!(first.credit(4, 6), 8);
    }

    #[test]
    fn an_ungranted_local_run_keeps_the_peer_grant_and_can_rejoin() {
        let group = Arc::new(RunCohort::default());
        let first = group.turn(0, 8);
        let second = group.turn(1, 8);
        first.join();
        second.join();
        assert_eq!(first.credit(0, 4), 8);
        assert_eq!(second.local_credit(0, 4), 0);
        assert_eq!(first.local_credit(4, 4), 4);
        assert_eq!(first.credit(8, 4), 8);
        assert_eq!(second.credit(8, 4), 0);
        assert_eq!(first.credit(16, 4), 0);
        assert_eq!(second.credit(8, 4), 8);
    }
}
