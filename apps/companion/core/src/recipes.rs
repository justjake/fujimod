//! Offline recipe library. Camera slots never identify local files.
use crate::app::Operation;
use fujimod_qr::{Document, Kind};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

mod fields;
use fields::{Field, fields};

#[derive(Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub enum Event {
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
    New {},
    Edit {},
    Cancel {},
    Change {
        key: String,
        value: String,
    },
    Save {},
    Saved {
        request: u64,
        error: Option<String>,
    },
    Close {},
}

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
            qr: "Share QR",
            json: "Share JSON",
        }
    }
}

#[derive(Default)]
pub struct Library {
    loaded: bool,
    loading: bool,
    items: Vec<Entry>,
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
            ops.push(Operation::LoadRecipes {});
        }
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
            New {} if self.draft.is_none() && self.selected.is_none() => {
                self.error = None;
                self.draft =
                    Some(self.create("", json!({"v":1,"name":"","film_simulation":"Provia"})));
            }
            Open { id } if self.draft.is_none() => self.open(id),
            Edit {} if self.draft.is_none() => {
                let Some(item) = self.selected().filter(|e| !e.film()) else {
                    return;
                };
                self.draft = Some(if item.protected() {
                    let mut d = item.document.clone();
                    d.as_object_mut().unwrap().remove("protected");
                    d["based_on"] = json!(item.filename);
                    d["name"] = json!(format!("{} REMIX", item.title()));
                    self.create("", d)
                } else {
                    item.clone()
                });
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
            Save {} => {
                if let Some(draft) = self.draft.clone().filter(can_save) {
                    self.save(draft, ops);
                }
            }
            Cancel {} => {
                self.draft = None;
                self.error = None;
            }
            Close {} if self.draft.is_none() => {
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

#[derive(Serialize, Clone)]
struct Export {
    filename: String,
    content: String,
    link: Option<String>,
    qr: &'static str,
    json: &'static str,
}
#[derive(Serialize)]
struct Row {
    id: u64,
    title: String,
    subtitle: String,
    credit: String,
    protected: bool,
    film: bool,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Detail {
    title: String,
    credit: String,
    description: String,
    fields: Vec<Field>,
    editing: bool,
    edit: Option<&'static str>,
    cancel: &'static str,
    done: &'static str,
    can_save: bool,
    export: Option<Export>,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Browser {
    favorites: &'static str,
    unavailable: &'static str,
    slots: Vec<String>,
    show_welcome: bool,
    library: &'static str,
    create: &'static str,
    import: &'static str,
    empty: &'static str,
    query: String,
    search: &'static str,
    filters: [&'static str; 3],
    filter: String,
    busy: bool,
    ready: bool,
    error: Option<String>,
    rows: Vec<Row>,
    detail: Option<Detail>,
}
impl Library {
    pub fn view(&self, registered: bool) -> Browser {
        let query = self.query.trim().to_lowercase();
        let filters = ["All", "My Recipes", "Custom Film Simulations"];
        let filter = if self.filter.is_empty() {
            filters[0]
        } else {
            &self.filter
        };
        let mut rows: Vec<_> = self
            .items
            .iter()
            .filter(|item| {
                let matches = if filter == filters[1] {
                    !item.original() && !item.film()
                } else if filter == filters[2] {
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
                title: if self.selected.is_none() {
                    "New Recipe".into()
                } else if editing {
                    self.selected().unwrap().title().to_owned()
                } else {
                    item.title().to_owned()
                },
                credit: item.credit(),
                description: text(&item.document, "description").to_owned(),
                fields: fields(item, &self.items, editing),
                editing,
                edit: (!item.film()).then_some(if item.protected() { "Remix" } else { "Edit" }),
                cancel: "Cancel",
                done: "Done",
                can_save: can_save(item) && self.pending.is_none(),
                export: if editing { None } else { self.export.clone() },
            });
        let browsing = self.query.is_empty() && filter == filters[0];
        Browser {
            favorites: "Favorites",
            unavailable: "Unavailable",
            slots: if registered && browsing {
                (1..=7).map(|n| format!("C{n}")).collect()
            } else {
                vec![]
            },
            show_welcome: !registered && browsing && self.items.is_empty(),
            library: "Library",
            create: "New Recipe",
            import: "Import",
            empty: if self.items.is_empty() {
                "No recipes"
            } else {
                "No matches"
            },
            query: self.query.clone(),
            search: "Search recipes, films and authors",
            filters,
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
