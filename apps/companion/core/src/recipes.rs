//! Offline recipe library. Camera slots never identify local files.
use facet::Facet;
#[derive(Clone, Debug, Serialize, Deserialize, Facet)]
#[repr(C)]
pub enum FileTask {
    LoadRecipes,
    SaveRecipes { request: u64, content: String },
}
impl crux_core::capability::Operation for FileTask {
    type Output = ();
}
use FileTask as Operation;
use fujimod_qr::{Document, Kind};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

mod fields;
#[cfg(any(test, feature = "studio"))]
mod studio;
use fields::{Field, fields};

#[derive(Serialize, Deserialize, Debug, Clone, Facet)]
#[repr(C)]
pub enum LibraryEvent {
    Loaded {
        content: Option<String>,
        error: Option<String>,
    },
    Imported {
        filename: String,
        content: String,
    },
    Failure {
        message: String,
    },
    Search {
        text: String,
    },
    Filter {
        id: String,
    },
    Open {
        id: u64,
    },
    New,
    Edit,
    Remix,
    Cancel,
    Change {
        key: String,
        value: String,
    },
    Save,
    Saved {
        request: u64,
        error: Option<String>,
    },
    Close,
}

pub use LibraryEvent as Event;
#[derive(Clone, Serialize, Deserialize)]
struct Entry {
    id: u64,
    filename: String,
    document: Value,
}
fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or_default()
}
fn valid(v: &Value) -> bool {
    !text(v, "name").trim().is_empty()
        && (!text(v, "film_simulation").trim().is_empty() || !text(v, "base").trim().is_empty())
        && ["protected", "source_url", "based_on", "remixed_by"]
            .into_iter()
            .all(|k| {
                v.get(k).is_none_or(|field| {
                    if k == "protected" {
                        field.is_boolean()
                    } else {
                        field.is_string()
                    }
                })
            })
}
impl Entry {
    fn film(&self) -> bool {
        text(&self.document, "film_simulation").is_empty()
    }
    fn original(&self) -> bool {
        let d = &self.document;
        !text(d, "source_url").is_empty()
            && text(d, "based_on").is_empty()
            && text(d, "remixed_by").is_empty()
    }
    fn protected(&self) -> bool {
        self.original() || self.document["protected"] == true
    }
    fn title(&self) -> &str {
        text(&self.document, "name")
    }
    fn simulation(&self) -> &str {
        text(
            &self.document,
            if self.film() {
                "base"
            } else {
                "film_simulation"
            },
        )
    }
    fn credit(&self) -> String {
        let author = text(&self.document, "author");
        let remix = text(&self.document, "remixed_by");
        [
            (!author.is_empty()).then(|| author.to_string()),
            (!remix.is_empty()).then(|| format!("Remixed by {remix}")),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ")
    }
    fn share(&self) -> Export {
        let content = serde_json::to_string_pretty(&self.document).unwrap();
        let link = (!self.film())
            .then(|| {
                Document::new(Kind::Recipe, &content)
                    .and_then(|doc| {
                        doc.symbol()?;
                        doc.link()
                    })
                    .ok()
            })
            .flatten();
        Export {
            content,
            link,
            filename: self.filename.clone(),
        }
    }
}

#[derive(Default)]
pub struct Library {
    loaded: bool,
    loading: bool,
    items: Vec<Entry>,
    previews: std::collections::BTreeMap<u64, u32>,
    query: String,
    filter: String,
    selected: Option<u64>,
    export: Option<Export>,
    draft: Option<Entry>,
    pending: Option<(u64, Entry)>,
    sequence: u64,
    error: Option<String>,
}

impl Library {
    pub fn load(&mut self, ops: &mut Vec<Operation>) {
        if !self.loaded && !self.loading {
            self.loading = true;
            ops.push(Operation::LoadRecipes);
        }
    }
    pub fn summary(&self, id: u64) -> Option<(&str, Option<u32>)> {
        self.items
            .iter()
            .find(|item| item.id == id)
            .map(|item| (item.title(), self.previews.get(&id).copied()))
    }
    pub fn applicable(&self) -> Option<u64> {
        self.selected()
            .filter(|e| !e.film() && self.draft.is_none() && self.pending.is_none())
            .map(|e| e.id)
    }
    pub fn has_detail(&self) -> bool {
        self.selected.is_some() || self.draft.is_some()
    }
    pub fn editing(&self) -> bool {
        self.draft.is_some()
    }
    fn selected(&self) -> Option<&Entry> {
        self.items
            .iter()
            .find(|item| Some(item.id) == self.selected)
    }
    fn open(&mut self, id: u64) {
        if let Some(item) = self.items.iter().find(|item| item.id == id) {
            self.export = Some(item.share());
            self.selected = Some(id);
            self.error = None;
        }
    }
    fn create(&self, filename: &str, document: Value) -> Entry {
        let id = self.items.len() as u64 + 1;
        let usable = filename.to_ascii_uppercase();
        let free = |s: &str| {
            self.items
                .iter()
                .all(|item| !item.filename.eq_ignore_ascii_case(s))
        };
        let filename = if usable.strip_suffix(".JSN").is_some_and(|name| {
            (1..=8).contains(&name.len())
                && name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        }) && free(&usable)
        {
            usable
        } else {
            (id..)
                .map(|i| format!("FM{i:06}.JSN"))
                .find(|s| free(s))
                .unwrap()
        };
        Entry {
            id,
            filename,
            document,
        }
    }
    fn save(&mut self, item: Entry, ops: &mut Vec<Operation>) {
        let mut next = self.items.clone();
        if let Some(old) = next.iter_mut().find(|e| e.id == item.id) {
            if old.protected() || old.film() {
                return;
            }
            *old = item.clone();
        } else {
            next.push(item.clone());
        }
        self.sequence += 1;
        self.pending = Some((self.sequence, item));
        self.error = None;
        ops.push(Operation::SaveRecipes {
            request: self.sequence,
            content: serde_json::to_string(&next).unwrap(),
        });
    }
    pub fn update(&mut self, event: Event, ops: &mut Vec<Operation>) {
        use Event::*;
        match event {
            Loaded { content, error } if self.loading => {
                self.loading = false;
                self.error = error;
                if self.error.is_some() {
                    return;
                }
                match serde_json::from_str::<Vec<Entry>>(content.as_deref().unwrap_or("[]")) {
                    Ok(items)
                        if items
                            .iter()
                            .enumerate()
                            .all(|(i, e)| e.id == i as u64 + 1 && valid(&e.document)) =>
                    {
                        self.items = items;
                        self.loaded = true;
                    }
                    _ => self.error = Some("Couldn’t read the recipe library.".into()),
                }
            }
            Saved { request, error }
                if self.pending.as_ref().is_some_and(|(r, _)| *r == request) =>
            {
                let (_, item) = self.pending.take().unwrap();
                if error.is_some() {
                    self.error = error;
                    return;
                }
                let id = item.id;
                if let Some(old) = self.items.iter_mut().find(|e| e.id == id) {
                    *old = item;
                } else {
                    self.items.push(item);
                }
                self.draft = None;
                self.filter.clear();
                self.query.clear();
                self.open(id);
            }
            _ if !self.loaded || self.pending.is_some() => {}
            Failure { message } => self.error = Some(message),
            Search { text } => self.query = text,
            Filter { id } => self.filter = id,
            Imported { filename, content } if self.draft.is_none() && self.selected.is_none() => {
                let Ok(document) = serde_json::from_str::<Value>(&content) else {
                    self.error = Some("Invalid JSON file.".into());
                    return;
                };
                if !valid(&document) {
                    self.error = Some("Choose a named recipe or film simulation.".into());
                    return;
                }
                if let Some(old) = self.items.iter().find(|item| item.document == document) {
                    self.open(old.id);
                } else {
                    self.save(self.create(&filename, document), ops);
                }
            }
            New if self.draft.is_none() && self.selected.is_none() => {
                self.error = None;
                self.draft =
                    Some(self.create("", json!({"v":1,"name":"","film_simulation":"Provia"})));
            }
            Open { id } if self.draft.is_none() => self.open(id),
            Edit if self.draft.is_none() => {
                self.draft = self
                    .selected()
                    .filter(|e| !e.film() && !e.protected())
                    .cloned();
            }
            Remix if self.draft.is_none() => {
                let Some(parent) = self.selected().filter(|e| !e.film()) else {
                    return;
                };
                let mut document = parent.document.clone();
                let fields = document.as_object_mut().unwrap();
                fields.remove("protected");
                // The previous remixer is credited on the parent, not the new copy.
                fields.remove("remixed_by");
                document["based_on"] = json!(parent.filename);
                let suffix = " REMIX";
                let name = parent.title();
                let mut end = name.len().min(63 - suffix.len());
                while !name.is_char_boundary(end) {
                    end -= 1;
                }
                document["name"] = json!(format!("{}{suffix}", &name[..end]));
                self.draft = Some(self.create("", document));
            }
            Change { key, value } => {
                let Some(draft) = &self.draft else {
                    return;
                };
                if let Some(field) = fields(draft, &self.items, true)
                    .iter()
                    .find(|field| field.key == key)
                    && let Some(next) = field.parse(&value)
                {
                    let d = &mut self.draft.as_mut().unwrap().document;
                    if next.is_null() {
                        d.as_object_mut().unwrap().remove(&key);
                    } else {
                        d[key] = next;
                    }
                    self.error = None;
                }
            }
            Save => {
                if let Some(draft) = self.draft.clone().filter(can_save) {
                    self.save(draft, ops);
                }
            }
            Cancel => {
                self.draft = None;
                self.error = None;
            }
            Close if self.draft.is_none() => {
                self.selected = None;
                self.export = None;
                self.error = None;
            }
            _ => {}
        }
    }
}

fn can_save(e: &Entry) -> bool {
    valid(&e.document)
        && e.title().len() <= 63
        && text(&e.document, "remixed_by").len() <= 63
        && text(&e.document, "author").len() <= 127
}

#[derive(Serialize, Clone, Facet)]
struct Export {
    filename: String,
    content: String,
    link: Option<String>,
}
#[derive(Serialize, Facet)]
struct Row {
    photo: Option<u32>,
    on_camera: bool,
    current: bool,
    id: u64,
    title: String,
    subtitle: String,
    credit: String,
    protected: bool,
    film: bool,
}
#[derive(Serialize, Facet)]
struct Detail {
    photo: Option<u32>,
    title: String,
    credit: String,
    description: String,
    fields: Vec<Field>,
    editing: bool,
    edit: Option<String>,
    remix: Option<String>,
    can_save: bool,
    export: Option<Export>,
}
#[derive(Serialize, Facet)]
pub struct Browser {
    total: u64,
    query: String,
    filters: Vec<String>,
    filter: String,
    busy: bool,
    ready: bool,
    error: Option<String>,
    rows: Vec<Row>,
    detail: Option<Detail>,
}
impl Library {
    #[cfg(test)]
    fn view(&self) -> Browser {
        self.browser(&[], None)
    }
    pub fn browser(&self, camera_items: &[u64], current: Option<u64>) -> Browser {
        let query = self.query.trim().to_lowercase();
        let mut filters = vec!["All", "Mine", "Film"];
        if !camera_items.is_empty() {
            filters.insert(2, "On Camera");
        }
        let filter = if self.filter.is_empty() {
            filters[0]
        } else {
            &self.filter
        };
        let mut rows: Vec<_> = self
            .items
            .iter()
            .filter(|item| {
                let matches = if filter == "Mine" {
                    !item.original() && !item.film()
                } else if filter == "On Camera" {
                    camera_items.contains(&item.id)
                } else if filter == "Film" {
                    item.film()
                } else {
                    true
                };
                matches
                    && (query.is_empty()
                        || [item.title(), item.simulation(), &item.credit()]
                            .iter()
                            .any(|s| s.to_lowercase().contains(&query)))
            })
            .map(|item| Row {
                photo: self.previews.get(&item.id).copied(),
                on_camera: camera_items.contains(&item.id),
                current: current == Some(item.id),
                id: item.id,
                title: item.title().to_string(),
                credit: item.credit(),
                subtitle: if item.film() {
                    format!("Custom film · {}", item.simulation())
                } else {
                    item.simulation().to_string()
                },
                protected: item.protected(),
                film: item.film(),
            })
            .collect();
        rows.sort_by_cached_key(|row| row.title.to_lowercase());
        let editing = self.draft.is_some();
        let detail = self
            .draft
            .as_ref()
            .or_else(|| self.selected())
            .map(|item| Detail {
                photo: self.previews.get(&item.id).copied(),
                title: if self.selected.is_none() {
                    "New Custom Setting".into()
                } else if editing {
                    self.selected().unwrap().title().to_owned()
                } else {
                    item.title().to_owned()
                },
                credit: item.credit(),
                description: text(&item.document, "description").to_owned(),
                fields: fields(item, &self.items, editing),
                editing,
                edit: (!editing && !item.film() && !item.protected()).then(|| "Edit".into()),
                remix: (!editing && !item.film()).then(|| "Remix".into()),

                can_save: can_save(item) && self.pending.is_none(),
                export: if editing { None } else { self.export.clone() },
            });
        Browser {
            total: self.items.len() as u64,
            query: self.query.clone(),
            filters: filters.iter().map(|s| (*s).to_owned()).collect(),
            filter: filter.to_string(),
            busy: self.loading || self.pending.is_some(),
            ready: self.loaded,
            error: self.error.clone(),
            rows,
            detail,
        }
    }
}

#[cfg(test)]
mod tests;
