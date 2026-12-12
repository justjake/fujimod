use async_trait::async_trait;
use fujimod_fuji_bluetooth::{background_sync::*, device::*, *};
use futures::{
    executor::block_on,
    future::{pending, ready},
    task::noop_waker,
};
use std::{
    future::Future,
    pin::pin,
    sync::{Arc, Mutex},
    task::{Context, Poll},
    time::Duration,
};
#[derive(Default)]
struct Data {
    subscriptions: Vec<Uuid>,
    unsubscribed: Vec<Uuid>,
    writes: Vec<(Uuid, Vec<u8>)>,
    prompts: [usize; 2],
    wait: bool,
    fail_write: bool,
    fail_unsubscribe: bool,
}
#[derive(Clone, Default)]
struct Gatt(Arc<Mutex<Data>>);
#[async_trait]
impl GattClient for Gatt {
    async fn has(&self, _: Uuid) -> Result<bool, Error> {
        Ok(true)
    }
    async fn secure(&self) -> Result<(), Error> {
        panic!()
    }
    async fn read(&self, id: Uuid) -> Result<Vec<u8>, Error> {
        assert_eq!(id, FujiBle::LOCATION_SYNC_ENABLED);
        Ok(vec![1, 0])
    }
    async fn write(&self, id: Uuid, v: &[u8]) -> Result<(), Error> {
        let mut d = self.0.lock().unwrap();
        d.writes.push((id, v.to_vec()));
        if d.fail_write {
            Err(Error::Transport("private".into()))
        } else {
            Ok(())
        }
    }
    async fn subscribe(&self, id: Uuid, indication: bool) -> Result<(), Error> {
        assert!(!indication);
        self.0.lock().unwrap().subscriptions.push(id);
        Ok(())
    }
    async fn next_value(&self, id: Uuid, _: Duration) -> Result<Option<Vec<u8>>, Error> {
        let wait = {
            let mut d = self.0.lock().unwrap();
            let i = if id == FujiBle::DATE_SYNC_STATE {
                0
            } else {
                assert_eq!(id, FujiBle::GEOTAG_UPDATE);
                1
            };
            if d.prompts[i] > 0 {
                d.prompts[i] -= 1;
                return Ok(Some(vec![0]));
            }
            d.wait
        };
        if wait { pending().await } else { Ok(None) }
    }
    async fn delay(&self, _: Duration) -> Result<(), Error> {
        panic!()
    }
    fn maximum_write_len(&self) -> usize {
        512
    }
}
#[async_trait]
impl SyncClient for Gatt {
    async fn unsubscribe(&self, id: Uuid) -> Result<(), Error> {
        let mut d = self.0.lock().unwrap();
        d.unsubscribed.push(id);
        if d.fail_unsubscribe {
            Err(Error::Transport("private".into()))
        } else {
            Ok(())
        }
    }
}
fn time() -> CameraTime {
    CameraTime {
        year: 2026,
        month: 1,
        day: 2,
        hour: 3,
        minute: 4,
        second: 5,
    }
}
struct Source {
    allowed: bool,
    age: u64,
    speed: Option<u32>,
    reads: usize,
}
impl Default for Source {
    fn default() -> Self {
        Self {
            allowed: true,
            age: 1,
            speed: Some(123),
            reads: 0,
        }
    }
}
impl Provider for Source {
    fn clock(&mut self) -> Result<Option<XAppTime>, Error> {
        self.reads += 1;
        Ok(Some(XAppTime {
            utc: time(),
            standard_offset_minutes: 345,
            daylight_saving: false,
        }))
    }
    fn location(&mut self) -> Result<Option<LocationSample>, Error> {
        self.reads += 1;
        Ok(Some(LocationSample {
            fix: LocationFix {
                latitude_e7: 1,
                longitude_e7: 2,
                altitude_m: 3,
                utc: time(),
            },
            measured_at: Duration::from_secs(if self.age == u64::MAX {
                101
            } else {
                100 - self.age
            }),
            speed_cm_per_sec: self.speed,
        }))
    }
    fn location_allowed(&self) -> bool {
        self.allowed
    }
    fn now(&self) -> Duration {
        Duration::from_secs(100)
    }
}
fn config() -> Config {
    Config {
        clock: true,
        location: true,
        maximum_fix_age: Duration::from_secs(5),
        wait_timeout: Duration::from_secs(1),
    }
}
fn service(g: Gatt, c: Config) -> Service<Gatt> {
    Service::new(Camera::new(g, Options::default()), c).unwrap()
}
#[test]
fn both_queues_are_fair_and_values_are_fresh() {
    block_on(async {
        let g = Gatt::default();
        g.0.lock().unwrap().prompts = [5, 5];
        let mut s = service(g.clone(), config());
        s.start(pending()).await.unwrap();
        let mut p = Source::default();
        for outcome in [
            Outcome::ClockSent,
            Outcome::LocationSent,
            Outcome::ClockSent,
            Outcome::LocationSent,
        ] {
            assert_eq!(s.step(&mut p, pending()).await.unwrap(), outcome);
        }
        assert_eq!(p.reads, 4);
        {
            let d = g.0.lock().unwrap();
            assert_eq!(d.subscriptions.len(), 2);
            assert_eq!(&d.writes[1].1[12..16], &123i32.to_le_bytes());
        }
        assert!(s.stop().await.is_empty());
        assert!(s.into_camera().is_ok());
    });
}
#[test]
fn denied_stale_and_missing_speed_never_write() {
    block_on(async {
        for (allowed, age, speed, outcome) in [
            (false, 1, Some(1), Outcome::PermissionDenied),
            (true, 6, Some(1), Outcome::StaleLocation),
            (true, u64::MAX, Some(1), Outcome::StaleLocation),
            (true, 1, None, Outcome::NoSpeed),
        ] {
            let g = Gatt::default();
            g.0.lock().unwrap().prompts = [0, 1];
            let mut c = config();
            c.clock = false;
            let mut s = service(g.clone(), c);
            s.start(pending()).await.unwrap();
            let mut p = Source {
                allowed,
                age,
                speed,
                reads: 0,
            };
            assert_eq!(s.step(&mut p, pending()).await.unwrap(), outcome);
            assert!(g.0.lock().unwrap().writes.is_empty());
            assert_eq!(g.0.lock().unwrap().subscriptions, [FujiBle::GEOTAG_UPDATE]);
        }
    });
}
#[test]
fn cancellation_and_cleanup_failure_remain_owned() {
    block_on(async {
        let g = Gatt::default();
        let mut s = service(g.clone(), config());
        s.start(pending()).await.unwrap();
        g.0.lock().unwrap().wait = true;
        {
            let mut p = Source::default();
            let mut f = pin!(s.step(&mut p, pending()));
            let w = noop_waker();
            assert!(matches!(
                f.as_mut().poll(&mut Context::from_waker(&w)),
                Poll::Pending
            ));
        }
        assert_eq!(s.state(), State::CleanupRequired);
        g.0.lock().unwrap().fail_unsubscribe = true;
        assert_eq!(s.stop().await.len(), 2);
        assert_eq!(g.0.lock().unwrap().unsubscribed.len(), 2);
        g.0.lock().unwrap().fail_unsubscribe = false;
        assert!(s.stop().await.is_empty());
        let mut s = service(Gatt::default(), config());
        assert!(matches!(s.start(ready(())).await, Err(SyncError::Canceled)));
        assert!(s.stop().await.is_empty());
    });
}
#[test]
fn failed_write_does_not_retry() {
    block_on(async {
        let g = Gatt::default();
        g.0.lock().unwrap().prompts = [1, 0];
        let mut c = config();
        c.location = false;
        let mut s = service(g.clone(), c);
        s.start(pending()).await.unwrap();
        g.0.lock().unwrap().fail_write = true;
        let e = s.step(&mut Source::default(), pending()).await.unwrap_err();
        assert!(!format!("{e:?}").contains("private"));
        assert_eq!(s.state(), State::CleanupRequired);
        assert!(matches!(
            s.step(&mut Source::default(), pending()).await,
            Err(SyncError::State)
        ));
        assert_eq!(g.0.lock().unwrap().writes.len(), 1);
    });
}

#[test]
fn location_prompt_wakes_while_clock_wait_is_pending() {
    block_on(async {
        let g = Gatt::default();
        {
            let mut data = g.0.lock().unwrap();
            data.prompts = [0, 1];
            data.wait = true;
        }
        let mut s = service(g.clone(), config());
        s.start(pending()).await.unwrap();
        assert_eq!(
            s.step(&mut Source::default(), pending()).await.unwrap(),
            Outcome::LocationSent
        );
        assert_eq!(g.0.lock().unwrap().writes.len(), 1);
        assert!(s.stop().await.is_empty());
    });
}

#[test]
fn host_scheduling_shares_consent_checks_and_preserves_camera_prompts() {
    block_on(async {
        let g = Gatt::default();
        g.0.lock().unwrap().prompts = [0, 1];
        let mut c = config();
        c.clock = false;
        let mut s = service(g.clone(), c);
        s.start(pending()).await.unwrap();
        let mut p = Source {
            allowed: false,
            ..Source::default()
        };
        assert!(matches!(
            s.sync_now(SyncRequest::Clock, &mut p, pending()).await,
            Err(SyncError::State)
        ));
        assert_eq!(
            s.sync_now(SyncRequest::Location, &mut p, pending())
                .await
                .unwrap(),
            Outcome::PermissionDenied
        );
        assert_eq!(p.reads, 0);
        p.allowed = true;
        p.age = 7;
        assert_eq!(
            s.sync_now(SyncRequest::Location, &mut p, pending())
                .await
                .unwrap(),
            Outcome::StaleLocation
        );
        p.age = 1;
        assert_eq!(
            s.sync_now(SyncRequest::Location, &mut p, pending())
                .await
                .unwrap(),
            Outcome::LocationSent
        );
        assert_eq!(g.0.lock().unwrap().prompts, [0, 1]);
        assert_eq!(
            s.step(&mut p, pending()).await.unwrap(),
            Outcome::LocationSent
        );
        assert_eq!(g.0.lock().unwrap().prompts, [0, 0]);
        assert!(s.stop().await.is_empty());
    });
}
