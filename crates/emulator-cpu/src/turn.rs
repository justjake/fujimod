//! A group of CPU workers that execute short, nonoverlapping grants.
use std::cell::Cell;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Default)]
pub struct RunCohort {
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
            joined: false,
            end: Cell::new(None),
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
    joined: bool,
    end: Cell<Option<u64>>,
}

impl RunTurn {
    pub fn join(&mut self) {
        assert!(!self.joined);
        self.cohort
            .state
            .fetch_or(1 << self.core, Ordering::Release);
        self.joined = true;
    }

    #[allow(deprecated)] // AtomicU64::fetch_update is available on the workspace MSRV.
    pub fn credit(&self, retired: u64, block_entries: u64) -> u64 {
        let owner = (u64::from(self.core) + 1) << 32;
        if let Some(end) = self.end.get() {
            let remaining = end.saturating_sub(retired);
            if remaining >= block_entries && remaining != 0 {
                return remaining;
            }
            self.end.set(None);
            self.cohort
                .state
                .fetch_update(Ordering::AcqRel, Ordering::Acquire, |state| {
                    debug_assert_eq!(state >> 32, owner >> 32);
                    Some(RunCohort::next(state as u32, self.core))
                })
                .ok();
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
}

impl Drop for RunTurn {
    #[allow(deprecated)]
    fn drop(&mut self) {
        if !self.joined {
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
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_grant_passes_before_shortening_a_block_and_on_worker_exit() {
        let group = Arc::new(RunCohort::default());
        let mut first = group.turn(0, 8);
        let mut second = group.turn(1, 8);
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
}
