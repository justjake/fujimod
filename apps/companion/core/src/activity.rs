//! Presentation and diagnostics for one receiver run. Times are Unix milliseconds.
use crate::delivery::DeliveryScreen;
use facet::Facet;
use serde::Serialize;

#[derive(Clone, Debug, Default, Facet, Serialize)]
pub struct ActivityScreen {
    pub phase: String,
    /// Widget phases before and after the stale deadline, including route changes.
    pub display_phase: String,
    pub stale_phase: String,
    pub progress: f64,
    pub completed: u32,
    pub depth: u32,
    pub received: u32,
    pub kilobytes_per_second: Option<u32>,
    pub remaining_seconds: Option<u32>,
    pub last_contact_ms: Option<i64>,
    pub stale_at_ms: Option<i64>,
    /// Camera-requested next contact, without grace.
    pub expect_at_ms: Option<i64>,
    /// Next contact plus the receiver's 60-second grace period.
    pub alert_at_ms: Option<i64>,
    pub switched_to_wifi: bool,
    pub announced: bool,
    /// Consume the following hints once per revision, even across repeated views.
    pub revision: u64,
    pub notify: bool,
    pub publish: bool,
    pub queue_change: bool,
    pub progress_sample: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Phase {
    #[default]
    Listening,
    Connected,
    Importing,
    Paused,
    Waiting,
    Complete,
}

impl Phase {
    fn label(self) -> &'static str {
        match self {
            Self::Listening => "listening",
            Self::Connected => "connected",
            Self::Importing => "importing",
            Self::Paused => "paused",
            Self::Waiting => "waiting",
            Self::Complete => "complete",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Content {
    phase: Phase,
    completed: u32,
    depth: u32,
    progress: f64,
    speed: Option<u32>,
    remaining: Option<u32>,
    contact: Option<i64>,
    switched: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Activity {
    content: Content,
    wifi: Option<bool>,
    last_update: Option<i64>,
    last_sample: Option<i64>,
    screen: ActivityScreen,
}

fn due(last: Option<i64>, now: i64) -> bool {
    last.is_none_or(|then| now < then || now.saturating_sub(then) >= 1000)
}

impl Activity {
    /// Reset transfer presentation while retaining the last camera contact.
    pub fn reset(&mut self) {
        let revision = self.screen.revision.wrapping_add(1);
        let contact = self.content.contact;
        let expect_at_ms = self.screen.expect_at_ms;
        let alert_at_ms = self.screen.alert_at_ms;
        *self = Self::default();
        self.content.contact = contact;
        self.screen.expect_at_ms = expect_at_ms;
        self.screen.alert_at_ms = alert_at_ms;
        self.screen.revision = revision;
    }

    fn clear_hints(&mut self) {
        self.screen.notify = false;
        self.screen.publish = false;
        self.screen.queue_change = false;
        self.screen.progress_sample = false;
    }

    pub fn route(&mut self, wifi: bool) {
        self.clear_hints();
        let previous = self.wifi.replace(wifi);
        let switched =
            wifi && (self.content.switched || (previous == Some(false) && self.content.depth > 0));
        if switched != self.content.switched {
            self.content.switched = switched;
            self.screen.publish = true;
            self.screen.revision = self.screen.revision.wrapping_add(1);
        }
    }

    pub fn hello(&mut self, now_ms: i64) {
        self.clear_hints();
        if !self.screen.announced && self.content.depth == 0 {
            self.set(
                Content {
                    phase: Phase::Connected,
                    contact: Some(now_ms),
                    ..Default::default()
                },
                now_ms,
            );
            self.screen.publish = true;
        }
    }

    fn set(&mut self, next: Content, now_ms: i64) {
        self.content = next;
        self.screen.notify = !self.screen.announced;
        self.screen.announced = true;
        self.screen.stale_at_ms = match next.phase {
            Phase::Connected | Phase::Complete => Some(now_ms.saturating_add(8000)),
            Phase::Importing => Some(now_ms.saturating_add(20000)),
            _ => None,
        };
        self.screen.revision = self.screen.revision.wrapping_add(1);
    }

    pub fn render(&mut self, delivery: &DeliveryScreen, now_ms: i64) {
        self.clear_hints();
        let prior = self.content;
        let contact = delivery
            .last_contact_ms
            .and_then(|ms| i64::try_from(ms).ok());
        if self.screen.expect_at_ms != delivery.expect_at_ms
            || self.screen.alert_at_ms != delivery.alert_at_ms
            || (contact.is_some() && self.content.contact != contact)
        {
            self.screen.expect_at_ms = delivery.expect_at_ms;
            self.screen.alert_at_ms = delivery.alert_at_ms;
            self.screen.revision = self.screen.revision.wrapping_add(1);
            self.screen.publish = delivery.current.is_none();
        }
        let next = match &delivery.current {
            Some(photo) => {
                let contact = delivery
                    .last_contact_ms
                    .and_then(|ms| i64::try_from(ms).ok());
                Content {
                    phase: match photo.status.as_str() {
                        "Paused" => Phase::Paused,
                        "Waiting for Camera" if delivery.issue.is_some() => Phase::Waiting,
                        _ => Phase::Importing,
                    },
                    completed: photo.completed,
                    depth: photo.depth,
                    progress: photo.photo_progress,
                    speed: photo.kilobytes_per_second,
                    remaining: photo.remaining_seconds,
                    contact: contact.or(prior.contact),
                    switched: prior.switched && contact == prior.contact,
                }
            }
            None if prior.depth == 0 => {
                self.content.contact = contact.or(prior.contact);
                return;
            }
            None if delivery.issue.is_some() => Content {
                phase: Phase::Waiting,
                contact: contact.or(prior.contact),
                ..prior
            },
            None => Content {
                phase: Phase::Complete,
                completed: prior.completed.saturating_add(prior.depth),
                contact: contact.or(prior.contact),
                ..Default::default()
            },
        };
        if next == prior {
            return;
        }
        self.set(next, now_ms);
        self.screen.received = delivery.current.as_ref().map_or(0, |p| p.received);
        self.screen.queue_change = prior.depth != next.depth;
        if self.screen.received > 0 && due(self.last_sample, now_ms) {
            self.last_sample = Some(now_ms);
            self.screen.progress_sample = true;
        }
        // Only intermediate byte updates share the one-second publication budget.
        if next.phase == Phase::Importing
            && prior.phase == next.phase
            && prior.depth == next.depth
            && prior.completed == next.completed
            && next.progress < 1.0
            && !due(self.last_update, now_ms)
        {
            return;
        }
        self.last_update = Some(now_ms);
        self.screen.publish = true;
    }

    pub fn view(&self) -> ActivityScreen {
        let c = self.content;
        let waiting = if c.switched {
            "disconnected"
        } else {
            "waiting"
        };
        let display = if c.phase == Phase::Waiting {
            waiting
        } else {
            c.phase.label()
        };
        let stale = match c.phase {
            Phase::Connected | Phase::Complete => "listening",
            Phase::Importing => waiting,
            _ => display,
        };
        ActivityScreen {
            phase: c.phase.label().into(),
            display_phase: display.into(),
            stale_phase: stale.into(),
            completed: c.completed,
            depth: c.depth,
            progress: c.progress,
            kilobytes_per_second: c.speed,
            remaining_seconds: c.remaining,
            last_contact_ms: c.contact,
            switched_to_wifi: c.switched,
            ..self.screen.clone()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::delivery::PhotoTransfer;

    fn snapshot(status: Option<&str>) -> DeliveryScreen {
        DeliveryScreen {
            current: status.map(|s| PhotoTransfer {
                filename: Some("DSCF0002.JPG".into()),
                completed: 2,
                depth: 1,
                total: 3,
                received: 64,
                size: 100,
                photo_progress: 0.64,
                queue_progress: 0.88,
                kilobytes_per_second: Some(486),
                remaining_seconds: Some(12),
                status: s.into(),
            }),
            last_contact_ms: Some(100_000),
            ..Default::default()
        }
    }

    #[test]
    fn idle_contact_projects_deadlines_without_a_photo_or_disconnect_clear() {
        let mut a = Activity::default();
        let mut d = DeliveryScreen {
            last_contact_ms: Some(1000),
            expect_at_ms: Some(11_000),
            alert_at_ms: Some(71_000),
            ..Default::default()
        };
        a.render(&d, 1000);
        assert_eq!(a.view().last_contact_ms, Some(1000));
        assert_eq!(a.view().expect_at_ms, Some(11_000));
        assert_eq!(a.view().alert_at_ms, Some(71_000));
        assert!(a.view().publish);
        let revision = a.view().revision;
        d.issue = Some("Disconnected".into());
        a.render(&d, 12_000);
        assert_eq!(a.view().expect_at_ms, Some(11_000));
        assert_eq!(a.view().revision, revision);
        d.last_contact_ms = Some(13_000);
        d.expect_at_ms = None;
        d.alert_at_ms = None;
        a.render(&d, 13_000);
        assert!(a.view().publish);
        assert_eq!(a.view().last_contact_ms, Some(13_000));
        assert_eq!(a.view().expect_at_ms, None);
        assert_eq!(a.view().alert_at_ms, None);
    }

    #[test]
    fn first_contact_once_and_no_idle_timeout_warning() {
        let mut a = Activity::default();
        a.render(&snapshot(None), 100_000);
        assert!(!a.view().announced);
        assert_eq!(a.view().phase, "listening");
        a.hello(100_000);
        let first = a.view();
        assert!(first.announced && first.publish && first.notify);
        assert_eq!(first.phase, "connected");
        a.hello(105_000);
        let v = a.view();
        assert!(!v.notify && !v.publish);
        assert_eq!(v.revision, first.revision);
        assert_eq!(v.last_contact_ms, Some(100_000));
        assert_eq!(v.stale_at_ms, Some(108_000));
        assert_eq!(v.stale_phase, "listening");
    }

    #[test]
    fn transfer_staleness_and_wifi_recovery() {
        let mut a = Activity::default();
        a.route(false);
        let mut d = snapshot(Some("Receiving"));
        a.render(&d, 100_000);
        assert!(a.view().notify);
        a.render(&d, 115_000);
        assert!(!a.view().publish);
        assert_eq!(a.view().stale_at_ms, Some(120_000));
        assert_eq!(a.view().stale_phase, "waiting");
        a.route(true);
        let v = a.view();
        assert!(v.publish && !v.notify);
        assert_eq!(v.display_phase, "importing");
        assert_eq!(v.stale_phase, "disconnected");
        assert_eq!(v.progress, 0.64);
        assert_eq!(v.kilobytes_per_second, Some(486));
        assert_eq!(v.remaining_seconds, Some(12));
        d.last_contact_ms = Some(122_000);
        a.render(&d, 122_000);
        assert!(!a.view().switched_to_wifi);
        assert_eq!(a.view().stale_at_ms, Some(142_000));
    }

    #[test]
    fn pause_failure_and_next_batch() {
        let mut a = Activity::default();
        a.route(true);
        a.render(&snapshot(Some("Paused")), 100_000);
        assert_eq!(a.view().phase, "paused");
        assert_eq!(a.view().stale_at_ms, None);
        let mut failed = snapshot(None);
        failed.issue = Some("Interrupted".into());
        a.render(&failed, 100_000);
        assert_eq!(a.view().display_phase, "waiting");
        assert_eq!(a.view().depth, 1);
        let mut d = snapshot(Some("Receiving"));
        a.render(&d, 100_000);
        a.render(&snapshot(None), 100_000);
        let v = a.view();
        assert_eq!(v.phase, "complete");
        assert_eq!(v.completed, 3);
        assert!(v.queue_change && v.publish);
        assert_eq!(v.stale_at_ms, Some(108_000));
        assert_eq!(v.stale_phase, "listening");
        d.last_contact_ms = Some(200_000);
        a.render(&d, 200_000);
        assert_eq!(a.view().phase, "importing");
        assert!(a.view().announced && !a.view().notify);
    }

    #[test]
    fn samples_and_publications_have_independent_budgets() {
        let mut a = Activity::default();
        let mut d = snapshot(Some("Receiving"));
        a.render(&d, 0);
        let v = a.view();
        assert!(v.queue_change && v.progress_sample && v.publish);
        assert_eq!(v.received, 64);
        d.last_contact_ms = Some(100_100);
        a.render(&d, 100);
        assert!(!a.view().publish && !a.view().progress_sample);
        d.current.as_mut().unwrap().depth = 2;
        a.render(&d, 900);
        assert!(a.view().publish && a.view().queue_change);
        d.last_contact_ms = Some(101_000);
        a.render(&d, 1000);
        assert!(a.view().progress_sample && !a.view().publish);
        d.current.as_mut().unwrap().photo_progress = 1.0;
        a.render(&d, 1100);
        assert!(a.view().publish && !a.view().progress_sample);
        d.issue = Some("Interrupted".into());
        d.current.as_mut().unwrap().status = "Waiting for Camera".into();
        a.render(&d, 1200);
        assert!(a.view().publish);
        assert_eq!(a.view().phase, "waiting");
    }

    #[test]
    fn stop_does_not_complete_pending_photos() {
        let mut a = Activity::default();
        a.render(&snapshot(Some("Receiving")), 100_000);
        a.reset();
        a.render(&snapshot(None), 100_001);
        let v = a.view();
        assert_eq!(v.phase, "listening");
        assert_eq!(v.completed, 0);
        assert!(!v.publish && !v.announced);
        a.hello(100_002);
        assert!(a.view().notify);
    }
}
