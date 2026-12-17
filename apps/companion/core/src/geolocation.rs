//! Session-scoped location consent. Camera Remote uses its own Wi-Fi network
//! and one explicit send, independent of the receive worker and import track.
use crate::{
    Transfers,
    connection::{Connect, Device, Fix},
};
use facet::Facet;
use fujimod_fuji_wireless::{
    client::{Access, Purpose},
    geotag::LegacyLocation,
    native,
};
use serde::{Deserialize, Serialize};
use std::{
    future::pending,
    net::Ipv4Addr,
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
    can_push: bool,
    busy: bool,
    pub(crate) recording: bool,
    status: Option<String>,
}

#[derive(Default)]
pub struct Geolocation {
    mode: GeoMode,
    power: GeoPower,
    authorized: bool,
    waiting: Option<Instant>,
    sending: Option<(Arc<()>, thread::JoinHandle<&'static str>)>,
    status: Option<&'static str>,
}

impl Geolocation {
    fn records(&self) -> bool {
        matches!(self.mode, GeoMode::Record | GeoMode::Both)
    }
    fn pushes(&self) -> bool {
        matches!(self.mode, GeoMode::Push | GeoMode::Both)
    }
    pub fn busy(&self) -> bool {
        self.waiting.is_some() || self.sending.is_some()
    }
    pub fn view(&self) -> GeoScreen {
        use GeoMode::*;
        use GeoPower::*;
        GeoScreen {
            modes: [
                (Off, "Off"),
                (Push, "Push to Camera"),
                (Record, "Record for Import"),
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
            can_push: self.pushes(),
            busy: self.busy(),
            recording: self.records() && self.authorized,
            status: self.status.map(str::to_owned),
        }
    }
    fn sampling(&self) -> Device {
        let (accuracy_m, distance_m) = match self.power {
            GeoPower::Saver => (1000, 200),
            GeoPower::Balanced => (100, 50),
            GeoPower::Detailed => (10, 10),
        };
        Device::Track(
            (self.authorized && (self.records() || self.waiting.is_some())).then_some(Sampling {
                accuracy_m,
                distance_m: if self.waiting.is_some() {
                    0
                } else {
                    distance_m
                },
                background: self.records(),
            }),
        )
    }
    pub fn select(&mut self, mode: GeoMode, service: &Transfers) -> Device {
        self.cancel();
        self.mode = mode;
        if !self.records() {
            self.authorized = false;
            service.track.lock().unwrap().clear();
        }
        if self.records() && !self.authorized {
            Device::RequestLocation
        } else {
            self.sampling()
        }
    }
    pub fn power(&mut self, power: GeoPower) -> Device {
        self.power = power;
        self.sampling()
    }
    pub fn cancel(&mut self) {
        self.waiting = None;
        // Dropping the sole strong reference revokes any pending disclosure.
        self.sending = None;
        self.status = None;
    }
    pub fn send(&mut self) -> Option<Device> {
        if !self.pushes() || self.busy() {
            return None;
        }
        self.waiting = Some(Instant::now());
        self.status = Some("Getting location…");
        Some(Device::RequestLocation)
    }
    pub fn permission(&mut self, granted: bool, service: &Transfers) -> Option<Device> {
        if self.mode == GeoMode::Off {
            return None;
        }
        if !granted {
            let stop = self.select(GeoMode::Off, service);
            self.status = Some("Location access denied");
            return Some(stop);
        }
        self.authorized = true;
        Some(self.sampling())
    }
    pub fn sample(&mut self, fix: Fix, service: &Transfers) -> Option<Device> {
        if !self.authorized || !fix.usable() {
            return None;
        }
        if self.records() {
            service.record(fix.clone());
        }
        let start = self.waiting?;
        if start.elapsed() >= WAIT {
            return self.tick();
        }
        if !fresh(&fix, OffsetDateTime::now_utc()) {
            return None;
        }
        self.waiting = None;
        let consent = Arc::new(());
        let permit = Arc::downgrade(&consent);
        match thread::Builder::new()
            .spawn(move || futures_lite::future::block_on(push(fix, permit)))
        {
            Ok(worker) => {
                self.sending = Some((consent, worker));
                self.status = Some("Sending location…");
            }
            Err(_) => self.status = Some("Couldn’t start location transfer"),
        }
        Some(self.sampling())
    }
    pub fn tick(&mut self) -> Option<Device> {
        if self.waiting.is_some_and(|start| start.elapsed() >= WAIT) {
            self.waiting = None;
            self.status = Some("No recent location available");
            return Some(self.sampling());
        }
        if self
            .sending
            .as_ref()
            .is_some_and(|(_, worker)| worker.is_finished())
        {
            let (_, worker) = self.sending.take().unwrap();
            self.status = Some(worker.join().unwrap_or("Location transfer failed"));
        }
        None
    }
}

impl Fix {
    pub(crate) fn usable(&self) -> bool {
        (0.0..=5000.0).contains(&self.accuracy)
            && (-90.0..=90.0).contains(&self.latitude)
            && (-180.0..=180.0).contains(&self.longitude)
            && self.time.is_finite()
    }
}

const WAIT: Duration = Duration::from_secs(30);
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

async fn push(fix: Fix, permit: Weak<()>) -> &'static str {
    let Ok(mut link) = native::open(
        Ipv4Addr::new(192, 168, 0, 1),
        None,
        "FujiMod",
        Purpose::Geotag,
        Duration::from_secs(6),
        pending(),
    )
    .await
    else {
        return "Join the X70 Wi-Fi network and try again";
    };
    // The legacy greeting is a name, not an authenticated pairing.
    let x70 = link
        .camera
        .name
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(|word| word.eq_ignore_ascii_case("X70"));
    let result = if !x70 {
        "Expected an X70 on camera Wi-Fi"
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
            Ok(()) => "Camera acknowledged location",
            Err(fujimod_fuji_wireless::Error::Canceled) => "Location expired",
            Err(_) => "Camera didn’t confirm location",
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
    fn push_requires_tap_and_stops_on_timeout_without_import_history() {
        let mut geo = Geolocation::default();
        let service = Transfers::default();
        assert!(geo.send().is_none());
        assert!(matches!(
            geo.select(GeoMode::Push, &service),
            Device::Track(None)
        ));
        assert!(matches!(geo.send(), Some(Device::RequestLocation)));
        assert!(geo.send().is_none());
        assert!(matches!(
            geo.permission(true, &service),
            Some(Device::Track(Some(Sampling {
                background: false,
                distance_m: 0,
                ..
            })))
        ));
        geo.sample(approximate(1.), &service);
        assert!(service.closest(1.).is_none());
        assert!(geo.waiting.is_some());
        geo.waiting = Some(Instant::now() - WAIT);
        assert!(matches!(geo.tick(), Some(Device::Track(None))));
        assert!(!geo.busy());
        geo.send();
        geo.select(GeoMode::Off, &service);
        assert!(geo.permission(true, &service).is_none());
        assert!(!geo.busy());
    }

    #[test]
    fn both_keeps_recording_when_push_expires_and_revocation_erases_track() {
        let mut geo = Geolocation::default();
        let service = Transfers::default();
        assert!(matches!(
            geo.select(GeoMode::Record, &service),
            Device::RequestLocation
        ));
        assert!(geo.send().is_none());
        assert!(matches!(
            geo.permission(true, &service),
            Some(Device::Track(Some(Sampling {
                background: true,
                distance_m: 50,
                accuracy_m: 100
            })))
        ));
        geo.sample(approximate(1.), &service);
        geo.select(GeoMode::Both, &service);
        assert!(matches!(
            geo.power(GeoPower::Saver),
            Device::Track(Some(Sampling {
                distance_m: 200,
                accuracy_m: 1000,
                ..
            }))
        ));
        geo.send();
        geo.waiting = Some(Instant::now() - WAIT);
        assert!(matches!(
            geo.tick(),
            Some(Device::Track(Some(Sampling {
                background: true,
                ..
            })))
        ));
        assert!(service.closest(1.).is_some());
        assert!(matches!(
            geo.permission(false, &service),
            Some(Device::Track(None))
        ));
        assert!(service.closest(1.).is_none());
        assert_eq!(geo.mode, GeoMode::Off);
    }
}
