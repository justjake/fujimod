//! New samples wake the paired Sync writer. Unpaired cameras
//! use Camera Remote. Neither transport reads the private import track.
use crate::{
    Transfers,
    connection::{Connect, Device, Fix},
};
use facet::Facet;
use fujimod_fuji_wireless::{
    client::{Access, Purpose},
    geotag::LegacyLocation,
};
use serde::{Deserialize, Serialize};
use std::{
    future::pending,
    sync::{Arc, Weak},
    thread,
    time::{Duration, Instant},
};
use time::OffsetDateTime;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Facet)]
#[repr(C)]
pub enum GeoMode {
    #[default]
    Off,
    Push,
    Record,
    Both,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Facet)]
#[repr(C)]
pub enum GeoPower {
    Saver,
    #[default]
    Balanced,
    Detailed,
}

#[derive(Clone, Debug, Serialize, Deserialize, Facet)]
pub struct Sampling {
    accuracy_m: u32,
    distance_m: u32,
    background: bool,
}

#[derive(Serialize, Facet)]
pub struct GeoChoice {
    title: String,
    event: Connect,
    selected: bool,
}
#[derive(Serialize, Facet)]
pub struct GeoScreen {
    modes: Vec<GeoChoice>,
    power: Vec<GeoChoice>,
    pub(crate) tracking: bool,
    status: Option<String>,
}

pub(crate) struct SyncLocation {
    pub(crate) camera: String,
    fix: Option<Fix>,
    pub(crate) wake: Weak<std::sync::mpsc::SyncSender<()>>,
}

impl SyncLocation {
    fn notify(&self) {
        if let Some(tx) = self.wake.upgrade() {
            // A queued wake already covers the latest fix. Never queue a track.
            let _ = tx.try_send(());
        }
    }

    pub(crate) fn current(&self) -> Option<(f64, LegacyLocation)> {
        let fix = self.fix.as_ref()?;
        Some((fix.time, encode(fix, OffsetDateTime::now_utc())?))
    }
}

#[derive(Default)]
pub struct Geolocation {
    mode: GeoMode,
    power: GeoPower,
    authorized: bool,
    // Only one pending fix and one reference for measuring movement.
    pending: Option<Fix>,
    acknowledged: Option<Fix>,
    attempted: Option<(Instant, f64)>,
    sending: Option<Flight>,
    status: Option<&'static str>,
}

struct Flight {
    // Dropping this token revokes permission to disclose a fix still in negotiation.
    _consent: Arc<()>,
    worker: thread::JoinHandle<Result<Fix, &'static str>>,
}

impl Geolocation {
    fn records(&self) -> bool {
        matches!(self.mode, GeoMode::Record | GeoMode::Both)
    }
    pub fn pushes(&self) -> bool {
        matches!(self.mode, GeoMode::Push | GeoMode::Both)
    }
    pub fn busy(&self) -> bool {
        self.pending.is_some() || self.sending.is_some()
    }
    pub fn view(&self) -> GeoScreen {
        use GeoMode::*;
        use GeoPower::*;
        GeoScreen {
            modes: [
                (Off, "Off"),
                (Push, "Push to Camera"),
                (Record, "Record and Tag Later"),
                (Both, "Both"),
            ]
            .into_iter()
            .map(|(mode, title)| GeoChoice {
                title: title.into(),
                event: Connect::Geotag(mode),
                selected: self.mode == mode,
            })
            .collect(),
            power: [
                (Saver, "Battery Saver"),
                (Balanced, "Balanced"),
                (Detailed, "High Accuracy"),
            ]
            .into_iter()
            .filter(|_| self.mode != Off)
            .map(|(power, title)| GeoChoice {
                title: title.into(),
                event: Connect::GeoPower(power),
                selected: self.power == power,
            })
            .collect(),
            tracking: self.authorized,
            status: self.status.map(str::to_owned),
        }
    }
    fn settings(&self) -> Sampling {
        let (accuracy_m, distance_m) = match self.power {
            GeoPower::Saver => (1000, 200),
            GeoPower::Balanced => (100, 50),
            GeoPower::Detailed => (10, 10),
        };
        Sampling {
            accuracy_m,
            distance_m,
            background: true,
        }
    }
    fn sampling(&self) -> Device {
        Device::Track(self.authorized.then(|| self.settings()))
    }
    pub fn select(&mut self, mode: GeoMode, service: &Transfers, camera: Option<&str>) -> Device {
        {
            let mut active = service.sync_location.lock().unwrap();
            let camera = camera.filter(|_| matches!(mode, GeoMode::Push | GeoMode::Both));
            if active.as_ref().map(|sync| sync.camera.as_str()) != camera {
                if let Some(old) = active.take() {
                    old.notify();
                }
                *active = camera.map(|camera| SyncLocation {
                    camera: camera.to_owned(),
                    fix: None,
                    wake: Weak::new(),
                });
            }
        }
        self.pending = None;
        self.acknowledged = None;
        self.attempted = None;
        self.sending = None;
        self.mode = mode;
        self.status = self.pushes().then_some("Waiting for location");
        if !self.records() {
            service.track.lock().unwrap().clear();
        }
        if mode == GeoMode::Off {
            self.authorized = false;
        } else if !self.authorized {
            return Device::RequestLocation;
        }
        self.sampling()
    }
    pub fn power(&mut self, power: GeoPower) -> Device {
        self.power = power;
        self.sampling()
    }
    pub fn permission(&mut self, granted: bool, service: &Transfers) -> Option<Device> {
        if self.mode == GeoMode::Off {
            return None;
        }
        if !granted {
            let stop = self.select(GeoMode::Off, service, None);
            self.status = Some("Location access denied");
            return Some(stop);
        }
        self.authorized = true;
        Some(self.sampling())
    }
    pub fn sample(&mut self, fix: Fix, service: &Transfers) {
        if !self.authorized || !fix.usable() {
            return;
        }
        if self.records() {
            service.record(fix.clone());
        }
        if !self.pushes() || !fresh(&fix, OffsetDateTime::now_utc()) {
            return;
        }
        if let Some(sync) = service.sync_location.lock().unwrap().as_mut() {
            if sync.fix.as_ref().is_none_or(|last| last.time < fix.time) {
                sync.fix = Some(fix);
                sync.notify();
                self.status = None;
            }
            return;
        }
        if self.pending.as_ref().is_none_or(|f| f.time < fix.time)
            && self.attempted.is_none_or(|(_, t)| t < fix.time)
        {
            self.pending = Some(fix);
        }
    }

    // Let the provider pace movement. Coalesce bursts while a previous connection
    // finishes and never replay a failed or interrupted write with the same fix.
    fn next_update(&mut self, now: Instant, utc: OffsetDateTime) -> Option<Fix> {
        if self.sending.is_some()
            || self
                .attempted
                .is_some_and(|(at, _)| now.duration_since(at) < Duration::from_secs(10))
        {
            return None;
        }
        let fix = self.pending.take()?;
        if !fresh(&fix, utc)
            || self
                .acknowledged
                .as_ref()
                .is_some_and(|last| last.distance_m(&fix) < f64::from(self.settings().distance_m))
        {
            return None;
        }
        self.attempted = Some((now, fix.time));
        Some(fix)
    }
    pub fn tick(&mut self) {
        if self
            .sending
            .as_ref()
            .is_some_and(|flight| flight.worker.is_finished())
        {
            let flight = self.sending.take().unwrap();
            self.status = Some(match flight.worker.join() {
                Ok(Ok(fix)) => {
                    self.acknowledged = Some(fix);
                    "Camera acknowledged location"
                }
                Ok(Err(message)) => message,
                Err(_) => "Location transfer failed",
            });
        }
        let Some(fix) = self.next_update(Instant::now(), OffsetDateTime::now_utc()) else {
            return;
        };
        let consent = Arc::new(());
        let permit = Arc::downgrade(&consent);
        match thread::Builder::new().spawn(move || {
            let _guard = crate::camera_remote::SESSION
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            permit.upgrade().ok_or("Location expired")?;
            futures_lite::future::block_on(push(fix, permit))
        }) {
            Ok(worker) => {
                self.sending = Some(Flight {
                    _consent: consent,
                    worker,
                });
                self.status = Some("Sending location…");
            }
            Err(_) => self.status = Some("Couldn’t start location transfer"),
        }
    }
}

impl Fix {
    fn distance_m(&self, other: &Self) -> f64 {
        let half_lat = (other.latitude - self.latitude).to_radians() / 2.;
        let half_lon = (other.longitude - self.longitude).to_radians() / 2.;
        let a = half_lat.sin().powi(2)
            + self.latitude.to_radians().cos()
                * other.latitude.to_radians().cos()
                * half_lon.sin().powi(2);
        12_742_000. * a.sqrt().min(1.).asin()
    }
    pub(crate) fn usable(&self) -> bool {
        (0.0..=5000.0).contains(&self.accuracy)
            && (-90.0..=90.0).contains(&self.latitude)
            && (-180.0..=180.0).contains(&self.longitude)
            && self.time.is_finite()
    }
}

// Fix.time uses the Foundation epoch on every bridge.
const REFERENCE: f64 = 978_307_200.;
fn fresh(fix: &Fix, now: OffsetDateTime) -> bool {
    let age = now.unix_timestamp_nanos() as f64 / 1e9 - REFERENCE - fix.time;
    (0.0..=60.0).contains(&age)
}
fn encode(fix: &Fix, now: OffsetDateTime) -> Option<LegacyLocation> {
    if !fix.usable() || !fresh(fix, now) {
        return None;
    }
    let ms = ((fix.time + REFERENCE) * 1000.).round() as i128;
    let t = OffsetDateTime::from_unix_timestamp_nanos(ms * 1_000_000).ok()?;
    let stamp = format!(
        "{:04}:{:02}:{:02} {:02}:{:02}:{:02}.{:03}",
        t.year(),
        t.month() as u8,
        t.day(),
        t.hour(),
        t.minute(),
        t.second(),
        t.millisecond()
    );
    LegacyLocation::from_degrees(fix.latitude, fix.longitude, &stamp).ok()
}

async fn push(fix: Fix, permit: Weak<()>) -> Result<Fix, &'static str> {
    const WAITING: &str = "Waiting for X70 Wi-Fi";
    let mut link = crate::camera_remote::open(Purpose::Geotag, None)
        .await
        .map_err(|_| WAITING)?;
    // The legacy greeting is a name, not an authenticated pairing.
    let x70 = link
        .camera
        .name
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(|word| word.eq_ignore_ascii_case("X70"));
    let result = if !x70 {
        Err(WAITING)
    } else {
        let access = Access {
            polls: 60,
            interval: Duration::from_millis(250),
        };
        let answer = link
            .session
            .send_location(access, Duration::from_secs(20), pending(), || {
                permit.upgrade()?;
                encode(&fix, OffsetDateTime::now_utc())
            })
            .await;
        match answer {
            Ok(()) => Ok(fix),
            Err(fujimod_fuji_wireless::Error::Canceled) => Err("Location expired"),
            Err(_) => Err("Camera didn’t confirm location"),
        }
    };
    let _ = link.session.close(Duration::from_secs(2)).await;
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn approximate(time: f64) -> Fix {
        Fix {
            time,
            latitude: -45.5,
            longitude: 90.25,
            accuracy: 3000.,
        }
    }

    #[test]
    fn fresh_approximate_fix_uses_measurement_time_in_utc() {
        let now = OffsetDateTime::from_unix_timestamp(978307260).unwrap();
        let fix = approximate(0.125);
        assert_eq!(
            encode(&fix, now).unwrap().as_str(),
            "4530.000000,S 09015.000000,E 00000.00,M 000.0,K 2001:01:01 00:00:00.125"
        );
        for t in [-1., 61., f64::NAN] {
            assert!(encode(&approximate(t), now).is_none());
        }
        assert!(
            encode(
                &Fix {
                    accuracy: -1.,
                    ..fix
                },
                now
            )
            .is_none()
        );
    }

    #[test]
    fn modes_control_background_recording_and_push_independently() {
        use GeoMode::*;
        for (mode, record, push) in [
            (Off, false, false),
            (Push, false, true),
            (Record, true, false),
            (Both, true, true),
        ] {
            let mut geo = Geolocation::default();
            let service = Transfers::default();
            let request = geo.select(mode, &service, None);
            assert_eq!(matches!(request, Device::RequestLocation), mode != Off);
            let action = geo.permission(true, &service);
            assert_eq!(
                matches!(
                    action,
                    Some(Device::Track(Some(Sampling {
                        background: true,
                        ..
                    })))
                ),
                mode != Off
            );
            let utc = OffsetDateTime::now_utc();
            let fix = approximate(utc.unix_timestamp() as f64 - REFERENCE - 1.);
            geo.sample(fix.clone(), &service);
            assert_eq!(service.closest(fix.time).is_some(), record);
            assert_eq!(geo.next_update(Instant::now(), utc).is_some(), push);
            geo.sample(
                Fix {
                    time: fix.time + 0.5,
                    ..fix.clone()
                },
                &service,
            );
            geo.select(Off, &service, None);
            assert!(!geo.busy());
            assert!(service.closest(fix.time).is_none());
            assert!(geo.permission(true, &service).is_none());
        }
    }

    #[test]
    fn movement_coalesces_and_record_only_cancels_pending_pushes() {
        let mut geo = Geolocation::default();
        let service = Transfers::default();
        geo.select(GeoMode::Both, &service, None);
        geo.permission(true, &service);
        let utc = OffsetDateTime::now_utc();
        let start = Instant::now();
        let t = utc.unix_timestamp() as f64 - REFERENCE - 30.;
        geo.sample(approximate(t), &service);
        geo.acknowledged = geo.next_update(start, utc);
        assert!(geo.acknowledged.is_some());
        geo.sample(approximate(t + 1.), &service);
        assert!(
            geo.next_update(start + Duration::from_secs(11), utc)
                .is_none()
        );
        for i in [2., 4., 3.] {
            geo.sample(
                Fix {
                    latitude: -45.51,
                    ..approximate(t + i)
                },
                &service,
            );
        }
        let later = start + Duration::from_secs(12);
        assert_eq!(geo.next_update(later, utc).unwrap().time, t + 4.);
        geo.sample(
            Fix {
                latitude: -45.52,
                ..approximate(t + 6.)
            },
            &service,
        );
        assert!(geo.next_update(later, utc).is_none());
        assert!(geo.busy());
        geo.select(GeoMode::Record, &service, None);
        assert!(
            geo.next_update(later + Duration::from_secs(12), utc)
                .is_none()
        );
        assert!(service.closest(t).is_some());
        geo.select(GeoMode::Push, &service, None);
        assert!(service.closest(t).is_none());
        assert!(matches!(
            geo.power(GeoPower::Saver),
            Device::Track(Some(Sampling {
                distance_m: 200,
                accuracy_m: 1000,
                ..
            }))
        ));
        geo.permission(false, &service);
        assert_eq!(geo.mode, GeoMode::Off);
    }
}
