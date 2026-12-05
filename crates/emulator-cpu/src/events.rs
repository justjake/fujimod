use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

/// Shared event latches for an Interactive window. The coordinator owns
/// sleeping processors. Workers can publish events when no recipient sleeps.
pub struct WindowEvents {
    active: AtomicBool,
    // Low bits hold pending events. High bits hold WFE registrations. Keeping
    // both in one word lets a WFE consume an event or register atomically.
    state: AtomicU64,
    cores: u32,
}

impl WindowEvents {
    pub fn new(cores: usize) -> Option<Self> {
        (1..=32).contains(&cores).then(|| Self {
            active: AtomicBool::new(false),
            state: AtomicU64::new(0),
            cores: u32::MAX >> (32 - cores),
        })
    }

    /// Start a window with all workers parked.
    pub fn begin(&self, waiters: u32) {
        self.state
            .store(u64::from(waiters) << 32, Ordering::Relaxed);
        self.active.store(true, Ordering::Release);
    }

    pub fn active(&self) -> bool {
        self.active.load(Ordering::Acquire)
    }

    /// Called by a running worker. A sleeping recipient needs the owner to
    /// handle the entire instruction, including any wake and latch changes.
    pub fn try_send(&self, local_core: Option<usize>) -> bool {
        let targets = u64::from(local_core.map_or(self.cores, |core| 1 << core));
        let mut state = self.state.load(Ordering::Acquire);
        loop {
            if state & (targets << 32) != 0 {
                return false;
            }
            if state & targets == targets {
                // An event register is a one-bit latch. This load is the
                // ordering point when all recipients already have an event.
                return true;
            }
            match self.state.compare_exchange_weak(
                state,
                state | targets,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => return true,
                Err(actual) => state = actual,
            }
        }
    }

    /// Take the event if one was already set or register a waiting processor.
    /// Only the coordinator registers and wakes waiters.
    pub fn wait(&self, core: usize, latched: bool) -> bool {
        let event = 1u64 << core;
        let waiter = event << 32;
        let mut state = self.state.load(Ordering::Acquire);
        loop {
            let waiting = !latched && state & event == 0;
            let next = if waiting {
                state | waiter
            } else {
                state & !(event | waiter)
            };
            match self
                .state
                .compare_exchange_weak(state, next, Ordering::AcqRel, Ordering::Acquire)
            {
                Ok(_) => return waiting,
                Err(actual) => state = actual,
            }
        }
    }

    /// Called by a running worker at WFE: take this core's pending event if
    /// one is latched, so the WFE completes without leaving the worker.
    pub fn try_consume(&self, core: usize) -> bool {
        let event = 1u64 << core;
        let mut state = self.state.load(Ordering::Acquire);
        loop {
            if state & event == 0 {
                return false;
            }
            match self.state.compare_exchange_weak(
                state,
                state & !event,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => return true,
                Err(actual) => state = actual,
            }
        }
    }

    pub fn wake(&self, core: usize) {
        self.state
            .fetch_and(!(1u64 << (32 + core)), Ordering::AcqRel);
    }

    /// Return unconsumed latches once all the workers have parked.
    pub fn finish(&self) -> u32 {
        self.active.store(false, Ordering::Release);
        self.state.swap(0, Ordering::AcqRel) as u32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_coalesce_and_local_events_stay_on_the_sending_core() {
        let events = WindowEvents::new(3).unwrap();
        events.begin(0);
        assert!(events.try_send(Some(1)));
        assert!(events.try_send(Some(1)));
        assert!(!events.wait(1, false));
        assert!(events.wait(1, false));
        assert!(events.wait(0, false));
        assert!(!events.try_send(None));
        events.wake(0);
        events.wake(1);
        assert!(events.try_send(None));
        assert!(!events.wait(1, true));
        assert_eq!(events.finish(), 0b101);
        assert!(!events.active());
    }

    #[test]
    fn a_worker_consumes_only_its_own_latched_event() {
        let events = WindowEvents::new(2).unwrap();
        events.begin(0);
        assert!(!events.try_consume(0));
        assert!(events.try_send(Some(1)));
        assert!(!events.try_consume(0));
        assert!(events.try_consume(1));
        assert!(!events.try_consume(1));
        assert!(events.try_send(None));
        assert!(events.try_consume(0));
        assert_eq!(events.finish(), 0b10);
    }

    #[test]
    fn registering_a_waiter_cannot_lose_a_concurrent_event() {
        let events = WindowEvents::new(1).unwrap();
        let ready = std::sync::Barrier::new(2);
        let done = std::sync::Barrier::new(2);
        let sent = AtomicBool::new(false);
        std::thread::scope(|scope| {
            let worker = scope.spawn(|| {
                for _ in 0..128 {
                    ready.wait();
                    sent.store(events.try_send(None), Ordering::Relaxed);
                    done.wait();
                }
            });
            for _ in 0..128 {
                events.begin(0);
                ready.wait();
                let waiting = events.wait(0, false);
                done.wait();
                assert_ne!(sent.load(Ordering::Relaxed), waiting);
                assert_eq!(events.finish(), 0);
            }
            worker.join().unwrap();
        });
    }
}
