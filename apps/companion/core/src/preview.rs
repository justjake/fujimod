//! Camera samples and in-memory transfers for the native Design Studio.
//! A pulse comes from the shell clock. No sample ever reaches the receiver or Photos.
use facet::Facet;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize, Facet)]
#[repr(C)]
pub enum PhotoInput {
    Filter(String),
    Select,
    SelectVisible,
    Tap(u32),
    Close,
    Rate(u8),
    Protect,
    Download,
    Trash,
    Pause,
}

#[derive(Clone, Serialize, Facet)]
pub struct Shot {
    pub id: u32,
    photo: u32,
    filename: String,
    pub saved: bool,
    rating: u8,
    protected: bool,
    selected: bool,
}

impl Shot {
    fn trashable(&self) -> bool {
        self.selected && !self.protected
    }
}

#[derive(Serialize, Facet)]
pub struct Day {
    date: String,
    count: String,
    shots: Vec<Shot>,
}

#[derive(Serialize, Facet)]
pub struct ImportProgress {
    photo: u32,
    subtitle: String,
    fraction: f64,
    paused: bool,
    action: String,
}

#[derive(Serialize, Facet)]
pub struct CameraPreview {
    pub name: String,
    connected: bool,
    battery: Option<u8>,
    link: String,
    service: String,
    location: String,
    pub status: String,
    transfer: Option<ImportProgress>,
    filters: Vec<String>,
    filter: String,
    selecting: bool,
    selection_title: String,
    pub import_title: String,
    can_import: bool,
    trash_confirmation: Option<String>,
    days: Vec<Day>,
    pub detail: Option<Shot>,
}

#[derive(Default)]
pub struct Album {
    pub connected: bool,
    days: [Vec<Shot>; 3],
    battery: Option<u8>,
    link: String,
    service: String,
    location: String,
    filter: usize,
    selecting: bool,
    open: Option<u32>,
    queue: Vec<u32>,
    total: usize,
    step: usize,
    paused: bool,
    started: bool,
}

const FILTERS: [&str; 3] = ["All", "Unsaved", "Saved"];
const STEPS: usize = 12;

impl Album {
    #[cfg(any(test, feature = "studio"))]
    pub fn sample(index: usize) -> Self {
        let (connected, battery, link, service, location) = match index {
            0 => (
                true,
                Some(76),
                "Wi-Fi · Phone hotspot",
                "Fujimod · JPEG as I shoot",
                "Sent to camera",
            ),
            1 => (
                true,
                Some(52),
                "Wi-Fi · Home network",
                "PC AUTO SAVE · Playback",
                "Tag on import",
            ),
            2 => (
                true,
                Some(91),
                "Bluetooth + Wi-Fi",
                "Camera hotspot · Manual",
                "Off",
            ),
            _ => (false, None, "Disconnected", "Last synced yesterday", "Off"),
        };
        let media = [177, 29, 110, 166, 121, 15, 16, 74, 164, 84, 85, 49];
        let days = std::array::from_fn(|day| {
            (day * 4..day * 4 + 4)
                .map(|i| {
                    let id = (428 + index * 1000 - i) as u32;
                    Shot {
                        id,
                        photo: media[(i + index * 3) % media.len()],
                        filename: format!("DSCF{id:04}"),
                        saved: matches!(i, 1 | 3 | 5 | 7 | 8 | 10),
                        rating: [0, 4, 0, 3, 5, 0, 0, 4, 0, 3, 0, 5][i],
                        protected: i == 4,
                        selected: false,
                    }
                })
                .collect()
        });
        Self {
            days,
            connected,
            battery,
            link: link.into(),
            service: service.into(),
            location: location.into(),
            ..Default::default()
        }
    }

    fn shots(&self) -> impl Iterator<Item = &Shot> {
        self.days.iter().flatten()
    }

    fn set_selecting(&mut self, selecting: bool) {
        self.selecting = selecting;
        for shot in self.days.iter_mut().flatten() {
            shot.selected = false;
        }
    }

    fn visible(filter: usize, s: &Shot) -> bool {
        match filter {
            1 => !s.saved,
            2 => s.saved,
            _ => true,
        }
    }

    fn targets(&self) -> impl Iterator<Item = u32> + '_ {
        self.shots()
            .filter(|s| {
                !s.saved
                    && if self.selecting {
                        s.selected
                    } else {
                        Self::visible(self.filter, s)
                    }
            })
            .map(|s| s.id)
    }

    pub fn start_incoming(&mut self) {
        if !self.started
            && let Some(first) = self.days.iter().flatten().next()
            && !first.saved
        {
            self.started = true;
            self.queue.push(first.id);
            self.total = 1;
        }
    }

    pub fn running(&self) -> bool {
        !self.paused && !self.queue.is_empty()
    }

    pub fn advance(&mut self) {
        if !self.running() {
            return;
        }
        self.step += 1;
        if self.step == STEPS {
            let id = self.queue.remove(0);
            if let Some(shot) = self.days.iter_mut().flatten().find(|s| s.id == id) {
                shot.saved = true;
                shot.selected = false;
            }
            self.step = 0;
        }
    }

    pub fn update(&mut self, input: PhotoInput) {
        use PhotoInput::*;
        match input {
            Close => self.open = None,
            Pause if !self.queue.is_empty() => self.paused = !self.paused,
            Rate(_) | Protect => {
                let Some(s) = self
                    .days
                    .iter_mut()
                    .flatten()
                    .find(|s| Some(s.id) == self.open)
                else {
                    return;
                };
                match input {
                    Rate(r) if r <= 5 => s.rating = if s.rating == r { 0 } else { r },
                    Protect => s.protected = !s.protected,
                    _ => {}
                }
            }
            _ if self.open.is_some() => {}
            Filter(name) => {
                if let Some(index) = FILTERS.iter().position(|f| *f == name)
                    && self.filter != index
                {
                    self.set_selecting(self.selecting);
                    self.filter = index;
                }
            }
            Select => self.set_selecting(!self.selecting),
            SelectVisible if self.selecting => {
                for shot in self.days.iter_mut().flatten() {
                    shot.selected = Self::visible(self.filter, shot);
                }
            }
            Tap(id) => {
                if let Some(shot) = self
                    .days
                    .iter_mut()
                    .flatten()
                    .find(|s| s.id == id && Self::visible(self.filter, s))
                {
                    if self.selecting {
                        shot.selected = !shot.selected;
                    } else {
                        self.open = Some(id);
                    }
                }
            }
            Trash
                if self.selecting && self.queue.is_empty() && self.shots().any(Shot::trashable) =>
            {
                for day in &mut self.days {
                    day.retain(|s| !s.trashable());
                }
                self.set_selecting(false);
            }
            Download if self.queue.is_empty() && self.connected => {
                let ids: Vec<_> = self.targets().collect();
                if ids.is_empty() {
                    return;
                }
                self.started = true;
                self.total = ids.len();
                self.queue = ids;
                self.set_selecting(false);
            }
            _ => {}
        }
    }

    pub fn view(&self, name: &str) -> CameraPreview {
        let days = self
            .days
            .iter()
            .zip(["Today", "Yesterday", "Monday"])
            .filter_map(|(shots, date)| {
                let shots: Vec<_> = shots
                    .iter()
                    .filter(|s| Self::visible(self.filter, s))
                    .cloned()
                    .collect();
                (!shots.is_empty()).then(|| Day {
                    date: date.into(),
                    count: if shots.len() == 1 {
                        "1 photo".into()
                    } else {
                        format!("{} photos", shots.len())
                    },
                    shots,
                })
            })
            .collect();
        let n = self.targets().count();
        let selected = self.shots().filter(|s| s.selected).count();
        let done = self.total - self.queue.len();
        let busy = !self.queue.is_empty();
        let transfer = self.queue.first().map(|id| {
            let shot = self
                .shots()
                .find(|shot| shot.id == *id)
                .expect("queued shot");
            let fraction = (done * STEPS + self.step) as f64 / (self.total * STEPS) as f64;
            ImportProgress {
                photo: shot.photo,
                subtitle: format!("{}.JPG · {:.0}%", shot.filename, fraction * 100.0),
                fraction,
                paused: self.paused,
                action: if self.paused {
                    "Resume import"
                } else {
                    "Pause import"
                }
                .into(),
            }
        });
        let status = if busy {
            match (self.paused, self.total) {
                (true, 1) => "Import paused".into(),
                (false, 1) => "Importing photo".into(),
                (true, total) => format!("Paused · {} of {total}", done + 1),
                (false, total) => format!("Importing {} of {total}", done + 1),
            }
        } else if done > 0 {
            format!(
                "{done} {} saved",
                if done == 1 { "photo" } else { "photos" }
            )
        } else if self.connected {
            "Connected".into()
        } else {
            "Offline · Cached photos".into()
        };
        CameraPreview {
            name: name.into(),
            connected: self.connected,
            battery: self.battery,
            link: self.link.clone(),
            service: self.service.clone(),
            location: self.location.clone(),
            status,
            transfer,
            filters: FILTERS.map(str::to_string).to_vec(),
            filter: FILTERS[self.filter].into(),
            selecting: self.selecting,
            selection_title: if self.selecting {
                format!("Done ({selected})")
            } else {
                "Select".into()
            },
            import_title: if self.selecting {
                format!("Import {n}")
            } else {
                format!("Import Unsaved ({n})")
            },
            can_import: !busy && n > 0 && self.connected,
            trash_confirmation: if self.selecting && !busy {
                match self.shots().filter(|s| s.trashable()).count() {
                    0 => None,
                    1 => Some("Delete 1 sample photo?".into()),
                    n => Some(format!("Delete {n} sample photos?")),
                }
            } else {
                None
            },
            days,
            detail: self.shots().find(|s| Some(s.id) == self.open).cloned(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use PhotoInput::*;

    #[test]
    fn select_all_uses_only_matches_and_trash_keeps_protection_and_dates() {
        let mut album = Album::sample(0);
        album.update(Select);
        assert!(album.view("X70").trash_confirmation.is_none());
        album.update(Tap(428));
        album.update(Filter("Saved".into()));
        album.update(SelectVisible);
        let view = album.view("X70");
        assert_eq!(view.selection_title, "Done (6)");
        assert!(!view.can_import);
        assert_eq!(
            view.trash_confirmation.as_deref(),
            Some("Delete 6 sample photos?")
        );
        album.update(Trash);
        album.update(Filter("All".into()));
        let view = album.view("X70");
        assert!(!view.selecting);
        assert_eq!(view.days[0].shots.len(), 2);
        assert_eq!(view.days[0].shots[1].id, 426);
        assert_eq!(view.days[1].date, "Yesterday");
        assert_eq!(view.days[1].shots[0].id, 424);
        album.update(Select);
        album.update(SelectVisible);
        assert_eq!(
            album.view("X70").trash_confirmation.as_deref(),
            Some("Delete 5 sample photos?")
        );
        album.update(Trash);
        album.update(Select);
        album.update(SelectVisible);
        assert!(album.view("X70").trash_confirmation.is_none());
        album.update(Trash);
        assert_eq!(album.shots().map(|s| s.id).collect::<Vec<_>>(), [424]);
    }

    #[test]
    fn paused_import_keeps_queued_samples() {
        let mut album = Album::sample(0);
        album.update(Download);
        album.update(Pause);
        album.update(Select);
        album.update(SelectVisible);
        album.update(Trash);
        let view = album.view("X70");
        assert!(view.trash_confirmation.is_none());
        assert!(view.transfer.unwrap().paused);
        assert_eq!(album.shots().count(), 12);
    }

    #[test]
    fn camera_scoped_culling_and_import() {
        let mut album = Album::sample(0);
        album.update(Tap(428));
        album.update(Protect);
        album.update(Rate(5));
        let shot = album.view("X70").detail.unwrap();
        assert!(shot.protected);
        assert_eq!(shot.rating, 5);
        album.update(Close);
        album.update(Filter("Unsaved".into()));
        album.update(Select);
        album.update(Tap(428));
        album.update(Tap(419));
        assert_eq!(album.view("X70").import_title, "Import 2");
        album.update(Download);
        album.update(Pause);
        album.advance();
        let paused = album.view("X70").transfer.unwrap();
        assert_eq!(paused.fraction, 0.0);
        assert_eq!(paused.action, "Resume import");
        assert_eq!(paused.photo, album.days[0][0].photo);
        album.update(Pause);
        for _ in 0..STEPS {
            album.advance();
        }
        let next = album.view("X70").transfer.unwrap();
        assert_eq!(next.photo, album.days[2][1].photo);
        assert_eq!(next.subtitle, "DSCF0419.JPG · 50%");
        assert_eq!(next.action, "Pause import");
        for _ in 0..STEPS {
            album.advance();
        }
        assert!(album.view("X70").transfer.is_none());
        assert_eq!(album.view("X70").status, "2 photos saved");
        assert!(album.days[0][0].saved && album.days[2][1].saved);
        assert!(!album.days[0][2].saved);
        let mut offline = Album::sample(3);
        offline.update(Download);
        assert!(!offline.running());
    }
}
