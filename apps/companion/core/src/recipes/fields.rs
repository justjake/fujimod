//! Open Fuji Recipe values. Keep unknown data in the document, including overrides.
use super::{Entry, text};
use serde::Serialize;
use serde_json::{Value, json};

#[derive(Serialize, facet::Facet)]
pub(super) struct Field {
    pub key: String,
    label: String,
    value: String,
    display: String,
    choices: Vec<Choice>,
    editable: bool,
}
#[derive(Serialize, facet::Facet)]
struct Choice {
    value: String,
    title: String,
}
impl Field {
    pub fn parse(&self, value: &str) -> Option<Value> {
        if !self.editable {
            return None;
        }
        if self.choices.is_empty() {
            return Some(if value.is_empty() && self.key != "name" {
                Value::Null
            } else {
                json!(value)
            });
        }
        if !self.choices.iter().any(|c| c.value == value) {
            return None;
        }
        if value.is_empty() {
            return Some(Value::Null);
        }
        Some(match self.key.as_str() {
            "film_simulation" | "dynamic_range" | "white_balance" => json!(value),
            _ => serde_json::from_str(value).ok()?,
        })
    }
}
fn choice(value: &str, title: &str) -> Choice {
    Choice {
        value: value.into(),
        title: title.into(),
    }
}
fn numbers(low: i32, high: i32, scale: i32) -> Vec<Choice> {
    (low..=high)
        .map(|i| {
            let v = f64::from(i) / f64::from(scale);
            choice(
                &v.to_string(),
                &if i > 0 {
                    format!("+{v}")
                } else {
                    v.to_string()
                },
            )
        })
        .collect()
}
fn value_string(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.as_f64().unwrap().to_string(),
        Value::Null => String::new(),
        _ => v.to_string(),
    }
}
pub(super) fn fields(item: &Entry, items: &[Entry], editing: bool) -> Vec<Field> {
    let d = &item.document;
    let mut fields = vec![];
    let mut push = |key: &str, label: &str, mut choices: Vec<Choice>, editable: bool| {
        if !(editing && editable) && d.get(key).is_none() {
            return;
        }
        let value = value_string(&d[key]);
        if !choices.is_empty() {
            if key != "film_simulation" {
                choices.insert(0, choice("", "Default"));
            }
            if !choices.iter().any(|c| c.value == value) {
                choices.push(choice(&value, &value));
            }
        }
        let display = choices
            .iter()
            .find(|c| c.value == value)
            .map(|c| c.title.clone())
            .unwrap_or_else(|| value.clone());
        fields.push(Field {
            key: key.into(),
            label: label.into(),
            value,
            display,
            choices: if editing { choices } else { vec![] },
            editable: editing && editable,
        });
    };
    if editing {
        push("name", "Name", vec![], true);
        if text(d, "based_on").is_empty() && text(d, "remixed_by").is_empty() {
            push("author", "Author", vec![], true);
        } else {
            push("remixed_by", "Remixed by", vec![], true);
        }
    }
    if item.film() {
        push("base", "Base film", vec![], false);
    } else {
        let mut films: Vec<_> = [
            "Provia",
            "Velvia",
            "Astia",
            "Classic Chrome",
            "Pro Neg. Hi",
            "Pro Neg. Std",
            "Monochrome",
            "Sepia",
            "Acros",
            "Eterna",
            "Classic Neg.",
            "Nostalgic Neg.",
            "Reala Ace",
        ]
        .into_iter()
        .map(|s| choice(s, s))
        .collect();
        films.extend(
            items
                .iter()
                .filter(|item| item.film())
                .map(|film| choice(&film.filename, film.title())),
        );
        push("film_simulation", "Film simulation", films, true);
        push(
            "dynamic_range",
            "Dynamic range",
            [
                ("dr_auto", "Auto"),
                ("dr100", "DR100"),
                ("dr200", "DR200"),
                ("dr400", "DR400"),
            ]
            .map(|(v, t)| choice(v, t))
            .into(),
            true,
        );
        push(
            "white_balance",
            "White balance",
            [
                ("auto", "Auto"),
                ("daylight", "Daylight"),
                ("shade", "Shade"),
                ("fluorescent_1", "Fluorescent 1"),
                ("fluorescent_2", "Fluorescent 2"),
                ("fluorescent_3", "Fluorescent 3"),
                ("incandescent", "Incandescent"),
                ("underwater", "Underwater"),
            ]
            .map(|(v, t)| choice(v, t))
            .into(),
            true,
        );
        push("wb_kelvin", "Color temperature", vec![], false);
        push("white_balance_red", "Red shift", numbers(-9, 9, 1), true);
        push("white_balance_blue", "Blue shift", numbers(-9, 9, 1), true);
        push("highlight", "Highlights", numbers(-4, 8, 2), true);
        push("shadow", "Shadows", numbers(-4, 8, 2), true);
        push("color", "Color", numbers(-4, 4, 1), true);
        push("sharpness", "Sharpness", numbers(-4, 4, 1), true);
        push("high_iso_nr", "High ISO NR", numbers(-4, 4, 1), true);
    }
    for (k, v) in d.as_object().unwrap() {
        if matches!(
            k.as_str(),
            "v" | "name" | "author" | "description" | "protected" | "remixed_by"
        ) || fields.iter().any(|field| &field.key == k)
        {
            continue;
        }
        let mut label = k.replace('_', " ");
        if let Some(letter) = label.get_mut(..1) {
            letter.make_ascii_uppercase();
        }
        let value = value_string(v);
        let display = match k.as_str() {
            "source_url" => {
                label = "Source".into();
                value.clone()
            }
            "based_on" => items
                .iter()
                .find(|entry| entry.filename.eq_ignore_ascii_case(&value))
                .map_or_else(|| value.clone(), |source| source.title().to_owned()),
            _ => value.clone(),
        };
        fields.push(Field {
            key: k.clone(),
            label,
            display,
            value,
            choices: vec![],
            editable: false,
        });
    }
    fields
}
