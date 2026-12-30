//! A dialog and what the user did with it, as text for the chat: the question the surface asked and the answer that
//! the tapped button carried (`docs/superpowers/specs/2026-12-29-question-and-answer-in-the-chat.md`, sections 3 to 6).
//!
//! The text becomes the assistant's and the user's own words, so it holds only what the user could see: texts, labels
//! and the values of inputs, never a value the button carried without showing it. Nothing of an obscured field's value
//! gets in, wherever else the surface shows it: every text and label that comes from the data goes through
//! [`Surface::resolve`], which refuses the paths of such fields.
//!
//! Paths are read as the renderer reads them (`a2ui_core`'s `DataModel`): empty segments count for nothing, so
//! `/pw/` is `/pw`.

use std::collections::{HashMap, HashSet};

use jiff::{civil, tz::TimeZone, Timestamp};
use serde::Serialize;
use serde_json::{Map, Value};

use crate::a2ui::{list_index, unescape};
use crate::ext::proposal::clean;
use crate::ui_runs::{cut, MAX_TITLE_CHARS};

/// The question of a surface with no readable text and no title.
const NO_QUESTION: &str = "Asked a question";
/// The label of a tapped button that shows no text.
const NO_LABEL: &str = "Tapped a button";
/// The value of an obscured field with something in it.
const ENTERED: &str = "entered";
/// The value of a field with nothing in it.
const LEFT_EMPTY: &str = "left empty";

/// A question a tool asked and what the user did, as the transcript entry stores it.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Exchange {
    asker: String,
    /// Markdown, as A2UI's `Text` is.
    question: String,
    /// `None`: the user dismissed the question.
    #[serde(skip_serializing_if = "Option::is_none")]
    answer: Option<Answer>,
    at_ms: i64,
}

#[derive(Debug, Serialize)]
pub(crate) struct Answer {
    fields: Vec<Field>,
    /// The tapped button's label, when the fields alone do not say what the user chose.
    #[serde(skip_serializing_if = "Option::is_none")]
    button: Option<String>,
}

#[derive(Debug, Serialize)]
pub(crate) struct Field {
    #[serde(skip_serializing_if = "Option::is_none")]
    label: Option<String>,
    value: String,
}

/// The exchange of the dialog `stored` (an ask's `surface_json`) that `asker` asked, answered at `at_ms` with `action`
/// (`{name, context, sourceComponentId}`; `None`: dismissed). A UTC time the user picked is told in `tz`. An error quotes
/// nothing of the dialog or the answer.
pub(crate) fn read(
    asker: &str,
    stored: &Value,
    action: Option<&Value>,
    at_ms: i64,
    tz: &TimeZone,
) -> Result<Exchange, String> {
    let components = json_text(&stored["components"]).ok_or("the components are unreadable")?;
    let data = json_text(&stored["data"]).ok_or("the data is unreadable")?;
    let surface = Surface::new(&components, &data)?;
    let answer = action
        .map(|action| {
            action["sourceComponentId"]
                .as_str()
                .and_then(|id| surface.by_id.get(id))
                .filter(|c| event(c).is_some())
                .map(|button| surface.answer(button, &action["context"], tz))
                .ok_or("the answer names no button of the dialog")
        })
        .transpose()?;
    Ok(Exchange {
        asker: asker.to_owned(),
        question: surface
            .question()
            .or_else(|| one_line(stored["title"].as_str()?))
            .unwrap_or_else(|| NO_QUESTION.to_owned()),
        answer,
        at_ms,
    })
}

/// Whether `id` is a component of `components` with an `event` action.
pub(crate) fn is_button(components: &Value, id: &str) -> bool {
    components
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_object)
        .any(|c| c.get("id").and_then(Value::as_str) == Some(id) && event(c).is_some())
}

type Component = Map<String, Value>;
/// The unescaped segments of a path into the data.
type Segments = Vec<String>;

/// A component on screen.
struct Placed<'a> {
    component: &'a Component,
    /// In a tab or in a modal's content, which the user may never have opened.
    tucked: bool,
    /// Part of a button's label.
    in_button: bool,
}

struct Surface<'a> {
    components: Vec<&'a Component>,
    by_id: HashMap<&'a str, &'a Component>,
    data: &'a Value,
    /// The paths of the obscured fields, and of what may hold one.
    secret: Vec<Segments>,
}

impl<'a> Surface<'a> {
    fn new(components: &'a Value, data: &'a Value) -> Result<Self, String> {
        let components: Vec<&Component> = components
            .as_array()
            .ok_or("the components are not a list")?
            .iter()
            .filter_map(Value::as_object)
            .collect();
        let by_id = components
            .iter()
            .filter_map(|c| Some((c.get("id")?.as_str()?, *c)))
            .collect();
        let secret = secret_paths(&components);
        Ok(Self {
            components,
            by_id,
            data,
            secret,
        })
    }

    /// Whether a value at `path` holds an obscured field's, or is part of one.
    fn is_secret(&self, path: &[String]) -> bool {
        self.secret
            .iter()
            .any(|s| s.iter().zip(path).all(|(a, b)| a == b))
    }

    /// What `value`, a component's text or label, shows: a literal, or the data at a path. `None` for a function call,
    /// a relative path, a secret one, and data that is no text.
    fn resolve(&self, value: &Value) -> Option<String> {
        let Some(path) = bound(value) else {
            return scalar(value);
        };
        if self.is_secret(&path) {
            return None;
        }
        scalar(lookup(self.data, &path)?)
    }

    /// `component`'s label, on one line.
    fn label(&self, component: &Component) -> Option<String> {
        one_line(&self.resolve(component.get("label")?)?)
    }

    /// The components that `from` shows, itself first, in the order of the screen. A list template's are left out.
    fn walk(&self, from: &str) -> Vec<Placed<'a>> {
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        let mut todo = vec![(from, false, false)];
        while let Some((id, tucked, in_button)) = todo.pop() {
            let Some((&id, &component)) = self.by_id.get_key_value(id) else {
                continue;
            };
            if !seen.insert(id) {
                continue;
            }
            let child = |key: &str| component.get(key).and_then(Value::as_str);
            let list = |key: &str| {
                component
                    .get(key)
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
            };
            let below = in_button || is_kind(component, "Button");
            let mut children: Vec<(&str, bool, bool)> = Vec::new();
            children.extend(list("children").filter_map(|c| Some((c.as_str()?, tucked, below))));
            children.extend(child("child").map(|c| (c, tucked, below)));
            children.extend(list("tabs").filter_map(|t| Some((t["child"].as_str()?, true, below))));
            children.extend(child("trigger").map(|c| (c, tucked, below)));
            children.extend(child("content").map(|c| (c, true, below)));
            todo.extend(children.into_iter().rev());
            out.push(Placed {
                component,
                tucked,
                in_button,
            });
        }
        out
    }

    /// The texts on screen but for the buttons' labels, a paragraph each. Data shown twice is told once, so that the
    /// question is never larger than the surface.
    fn question(&self) -> Option<String> {
        let mut told = HashSet::new();
        let texts: Vec<String> = self
            .walk("root")
            .into_iter()
            .filter(|p| !p.in_button && is_kind(p.component, "Text"))
            .filter_map(|p| p.component.get("text"))
            .filter(|text| bound(text).is_none_or(|path| told.insert(path)))
            .filter_map(|text| lines(&self.resolve(text)?))
            .collect();
        (!texts.is_empty()).then(|| texts.join("\n\n"))
    }

    /// What the user answered by tapping `button`, whose event carried `context`.
    fn answer(&self, button: &Component, context: &Value, tz: &TimeZone) -> Answer {
        let inputs: Vec<(Placed, Input, Segments)> = self
            .walk("root")
            .into_iter()
            .filter_map(|p| {
                let input = Input::of(p.component)?;
                let path = bound(p.component.get("value")?)?;
                Some((p, input, path))
            })
            .collect();
        // What an input on screen shows speaks for its value, not one in a tab or modal over the same path.
        let on_screen: HashSet<&Segments> = inputs
            .iter()
            .filter(|(placed, ..)| !placed.tucked)
            .map(|(.., path)| path)
            .collect();
        let carried = carried(button);
        let mut told = HashSet::new();
        let mut fields = Vec::new();
        for (placed, input, path) in &inputs {
            let Some(key) = carried.get(path) else {
                continue;
            };
            // Inputs over one value show the same: the first stands for all, so a value is never repeated.
            if told.contains(path) || (placed.tucked && on_screen.contains(path)) {
                continue;
            }
            let value = &context[key.as_str()];
            if placed.tucked && value == lookup(self.data, path).unwrap_or(&Value::Null) {
                continue;
            }
            let secret = self.is_secret(path);
            let text = if secret {
                Some(if is_empty(value) { LEFT_EMPTY } else { ENTERED }.to_owned())
            } else {
                input.shows(self, placed.component, value, tz)
            };
            if let Some(text) = text {
                told.insert(path);
                fields.push((secret, self.label(placed.component), text));
            }
        }
        // One field needs no label, but an obscured one says nothing without it.
        let alone = fields.len() == 1;
        let fields: Vec<Field> = fields
            .into_iter()
            .map(|(secret, label, value)| Field {
                label: label.filter(|_| secret || !alone),
                value,
            })
            .collect();
        let with_fields = self
            .components
            .iter()
            .filter(|c| {
                let carried = self::carried(c);
                inputs.iter().any(|(.., path)| carried.contains_key(path))
            })
            .count();
        Answer {
            button: (fields.is_empty() || with_fields > 1).then(|| self.button_label(button)),
            fields,
        }
    }

    fn button_label(&self, button: &Component) -> String {
        let child = button.get("child").and_then(Value::as_str);
        let texts: Vec<String> = child
            .map(|id| self.walk(id))
            .unwrap_or_default()
            .iter()
            .filter(|p| !p.tucked && is_kind(p.component, "Text"))
            .filter_map(|p| self.resolve(p.component.get("text")?))
            .collect();
        one_line(&texts.join(" ")).unwrap_or_else(|| NO_LABEL.to_owned())
    }
}

/// The components a user gives a value in.
#[derive(Clone, Copy)]
enum Input {
    Text,
    Check,
    Choice,
    Slider,
    DateTime,
}

impl Input {
    fn of(component: &Component) -> Option<Self> {
        Some(match component.get("component")?.as_str()? {
            "TextField" => Self::Text,
            "CheckBox" => Self::Check,
            "ChoicePicker" => Self::Choice,
            "Slider" => Self::Slider,
            "DateTimeInput" => Self::DateTime,
            _ => return None,
        })
    }

    /// What `component`, this input, shows for `value`; `None` for a value it does not show.
    fn shows(
        self,
        surface: &Surface,
        component: &Component,
        value: &Value,
        tz: &TimeZone,
    ) -> Option<String> {
        let text = match self {
            Self::Check => {
                let ticked = value.is_null().then_some(false).or(value.as_bool())?;
                return Some(if ticked { "Yes" } else { "No" }.to_owned());
            }
            // A slider always shows a number.
            Self::Slider => slider(surface, component, value)?,
            _ if value.is_null() => String::new(),
            Self::Text => scalar(value)?,
            Self::DateTime => date_time(component, value.as_str()?, tz),
            Self::Choice => chosen(surface, component, value)?,
        };
        Some(lines(&text).unwrap_or_else(|| LEFT_EMPTY.to_owned()))
    }
}

/// What the `Slider` `component` shows for `value`: the number held in its range, `min` (default 0) to `max` (default
/// 100), and `min` when `value` is no number. `None` when an end of the range cannot be read.
fn slider(surface: &Surface, component: &Component, value: &Value) -> Option<String> {
    let end = |key: &str, default: f64| {
        let Some(end) = component.get(key) else {
            return Some(default);
        };
        match bound(end) {
            Some(path) if !surface.is_secret(&path) => Some(
                lookup(surface.data, &path)
                    .and_then(Value::as_f64)
                    .unwrap_or(default),
            ),
            Some(_) => None,
            // A function call.
            None if end.is_object() => None,
            None => Some(end.as_f64().unwrap_or(default)),
        }
    };
    let min = end("min", 0.0)?;
    let max = end("max", 100.0)?.max(min);
    let held = value.as_f64().unwrap_or(min).clamp(min, max);
    // The value itself, when it is in the range: a large whole number keeps its digits.
    let shown = match value.as_number() {
        Some(n) if n.as_f64() == Some(held) => n.clone(),
        _ => serde_json::Number::from_f64(held)?,
    };
    Some(number(&shown))
}

/// The labels of the options of `picker` that `value` chooses. `None` when `value` is no choice, and when a chosen
/// option's label cannot be read.
fn chosen(surface: &Surface, picker: &Component, value: &Value) -> Option<String> {
    let mut values: Vec<&str> = match value {
        Value::String(one) => vec![one],
        Value::Array(all) => all.iter().filter_map(Value::as_str).collect(),
        _ => return None,
    };
    let is = |key: &str, want: &str| picker.get(key).and_then(Value::as_str) == Some(want);
    // Radio buttons show the first only.
    if !is("variant", "multipleSelection") && !is("displayStyle", "chips") {
        values.truncate(1);
    }
    let labels: Option<Vec<String>> = picker
        .get("options")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|o| o["value"].as_str().is_some_and(|v| values.contains(&v)))
        .map(|o| one_line(&surface.resolve(&o["label"])?))
        .collect();
    Some(labels?.join(", "))
}

/// `text`, the value of a `DateTimeInput`, as `2026-12-31`, `14:30` or both, by what the input asks for. Text that is
/// no date or time stays as it is, as in the input.
fn date_time(input: &Component, text: &str, tz: &TimeZone) -> String {
    let asks = |key: &str| input.get(key).and_then(Value::as_bool) == Some(true);
    let format = match (asks("enableDate"), asks("enableTime")) {
        (true, true) => "%Y-%m-%d %H:%M",
        (false, true) => "%H:%M",
        (_, false) => "%Y-%m-%d",
    };
    let local = match text.parse::<Timestamp>() {
        Ok(at) => Some(at.to_zoned_datetime(tz.clone()).datetime()),
        Err(_) => text.parse::<civil::DateTime>().ok().or_else(|| {
            let time = text
                .parse::<civil::Time>()
                .ok()
                .filter(|_| text.contains(':'))?;
            Some(civil::date(1970, 1, 1).to_datetime(time))
        }),
    };
    local.map_or_else(|| text.to_owned(), |at| at.strftime(format).to_string())
}

/// The paths of the obscured fields of `components`, on screen or not. One with a relative path may be drawn in any
/// list template, so it makes every list a secret too.
fn secret_paths(components: &[&Component]) -> Vec<Segments> {
    let mut out = Vec::new();
    let mut relative = false;
    for c in components {
        if is_kind(c, "TextField") && c.get("variant").and_then(Value::as_str) == Some("obscured") {
            for path in c.get("value").map(paths_in).unwrap_or_default() {
                relative |= !path.starts_with('/');
                // A path nothing can be told about could be any: the root covers all of them.
                out.push(segments(path).unwrap_or_default());
            }
        }
    }
    if relative {
        let lists = components
            .iter()
            .filter_map(|c| c.get("children")?["path"].as_str());
        out.extend(lists.map(|path| segments(path).unwrap_or_default()));
    }
    out
}

/// Every `@path` in `value`, also those in the arguments of a function call.
fn paths_in(value: &Value) -> Vec<&str> {
    match value {
        Value::Object(o) => o
            .iter()
            .flat_map(|(key, v)| match v.as_str() {
                Some(path) if key == "@path" => vec![path],
                _ => paths_in(v),
            })
            .collect(),
        Value::Array(a) => a.iter().flat_map(paths_in).collect(),
        _ => Vec::new(),
    }
}

/// The context keys of `button`'s event that carry the data at a path, by that path.
fn carried(button: &Component) -> HashMap<Segments, &String> {
    event(button)
        .and_then(|e| e.get("context")?.as_object())
        .into_iter()
        .flatten()
        .filter_map(|(key, v)| Some((bound(v)?, key)))
        .collect()
}

/// The event that `component`'s action sends, if it is a button that sends one.
fn event(component: &Component) -> Option<&Component> {
    component.get("action")?.get("event")?.as_object()
}

fn is_kind(component: &Component, kind: &str) -> bool {
    component.get("component").and_then(Value::as_str) == Some(kind)
}

/// The path of `value`, when it is exactly `{"@path": <absolute path>}`.
fn bound(value: &Value) -> Option<Segments> {
    let o = value.as_object().filter(|o| o.len() == 1)?;
    segments(o.get("@path")?.as_str().filter(|p| p.starts_with('/'))?)
}

/// The segments of `path`, a relative one taken from the root. `None` for a bad escape.
fn segments(path: &str) -> Option<Segments> {
    path.split('/')
        .filter(|s| !s.is_empty())
        .map(unescape)
        .collect()
}

fn lookup<'v>(data: &'v Value, path: &[String]) -> Option<&'v Value> {
    path.iter().try_fold(data, |at, segment| match at {
        Value::Object(o) => o.get(segment),
        Value::Array(a) => a.get(list_index(segment)?),
        _ => None,
    })
}

/// `value` as the renderer writes it in a text; `None` for a list, an object and `null`.
fn scalar(value: &Value) -> Option<String> {
    match value {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(number(n)),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

/// `n` without the decimals of a whole number.
fn number(n: &serde_json::Number) -> String {
    let text = n.to_string();
    text.strip_suffix(".0").map(str::to_owned).unwrap_or(text)
}

fn is_empty(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::String(s) => s.is_empty(),
        Value::Array(a) => a.is_empty(),
        _ => false,
    }
}

/// The JSON that the text `value` holds.
fn json_text(value: &Value) -> Option<Value> {
    serde_json::from_str(value.as_str()?).ok()
}

/// `text` with each line cleaned ([`clean`]) and its line breaks kept; `None` when nothing is left.
fn lines(text: &str) -> Option<String> {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let cleaned: Vec<String> = text.trim().split('\n').map(clean).collect();
    Some(cleaned.join("\n")).filter(|t| !t.is_empty())
}

/// `text` cleaned, on one line of at most [`MAX_TITLE_CHARS`] characters; `None` when nothing is left.
fn one_line(text: &str) -> Option<String> {
    Some(cut(&lines(text)?.replace('\n', " "), MAX_TITLE_CHARS))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::ui_runs::MAX_TITLE_CHARS;

    const AT: i64 = 1_798_000_000_000;

    fn stored(components: &Value, data: &Value, title: Option<&str>) -> Value {
        json!({
            "components": components.to_string(), "data": data.to_string(),
            "title": title,
        })
    }

    fn tap(id: &str, context: Value) -> Value {
        json!({"name": "go", "context": context, "sourceComponentId": id})
    }

    /// The exchange as it is stored.
    fn exchange(components: &Value, data: &Value, action: Option<&Value>) -> Value {
        let tz = TimeZone::get("Europe/Berlin").unwrap();
        let read = read(
            "Assistant",
            &stored(components, data, None),
            action,
            AT,
            &tz,
        )
        .unwrap();
        serde_json::to_value(read).unwrap()
    }

    /// The answer as `label=value` per field, a bar, then the button.
    fn answer(components: &Value, data: &Value, id: &str, context: Value) -> String {
        shown(&exchange(components, data, Some(&tap(id, context))))
    }

    fn shown(exchange: &Value) -> String {
        let answer = &exchange["answer"];
        let fields: Vec<String> = answer["fields"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| match f["label"].as_str() {
                Some(label) => format!("{label}={}", f["value"].as_str().unwrap()),
                None => f["value"].as_str().unwrap().to_owned(),
            })
            .collect();
        format!(
            "{}|{}",
            fields.join(";"),
            answer["button"].as_str().unwrap_or_default()
        )
    }

    fn at(path: &str) -> Value {
        json!({ "@path": path })
    }

    /// Button `id` over text `<id>_label`, which says `label`.
    fn button(id: &str, label: &str, context: Value) -> [Value; 2] {
        [
            json!({"id": id, "component": "Button", "child": format!("{id}_label"),
                   "action": {"event": {"name": "go", "context": context}}}),
            json!({"id": format!("{id}_label"), "component": "Text", "text": label}),
        ]
    }

    /// `components` under a root that shows those named `children`.
    fn column(children: &[&str], components: Vec<Value>) -> Value {
        let mut all = vec![json!({"id": "root", "component": "Column", "children": children})];
        all.extend(components);
        Value::Array(all)
    }

    /// `ask_user`'s surface.
    fn ask_user() -> Value {
        let mut parts = vec![
            json!({"id": "question", "component": "Text", "text": "Which colour?"}),
            json!({"id": "field", "component": "TextField", "label": "Or answer in your own words",
                   "value": at("/value")}),
        ];
        parts.extend(button("option_0", "red", json!({"index": 0})));
        parts.extend(button("option_1", "green", json!({"index": 1})));
        parts.extend(button("send", "Send", json!({"value": at("/value")})));
        column(
            &["question", "option_0", "option_1", "field", "send"],
            parts,
        )
    }

    #[test]
    fn an_option_gives_its_label() {
        let x = exchange(
            &ask_user(),
            &json!({"value": ""}),
            Some(&tap("option_1", json!({"index": 1}))),
        );
        assert_eq!(
            x,
            json!({"asker": "Assistant", "question": "Which colour?", "atMs": AT,
                   "answer": {"fields": [], "button": "green"}})
        );
    }

    #[test]
    fn send_gives_the_typed_text() {
        let x = exchange(
            &ask_user(),
            &json!({"value": ""}),
            Some(&tap("send", json!({"value": " blue "}))),
        );
        assert_eq!(x["answer"], json!({"fields": [{"value": "blue"}]}));
        assert_eq!(
            answer(&ask_user(), &json!({}), "send", json!({"value": "  "})),
            "left empty|"
        );
    }

    #[test]
    fn several_fields_keep_labels_and_order() {
        let mut parts = vec![
            json!({"id": "name", "component": "TextField", "label": at("/labels/name"), "value": at("/name")}),
            json!({"id": "ok", "component": "CheckBox", "label": "Agree", "value": at("/ok")}),
            json!({"id": "pick", "component": "ChoicePicker", "label": "Sizes", "variant": "multipleSelection",
                   "options": [{"label": "Small", "value": "s"}, {"label": "Medium", "value": "m"},
                               {"label": "Large", "value": "l"}], "value": at("/pick")}),
            json!({"id": "many", "component": "Slider", "label": "Count", "max": 10, "value": at("/many")}),
            json!({"id": "when", "component": "DateTimeInput", "label": "When", "enableDate": true,
                   "enableTime": true, "value": at("/when")}),
            json!({"id": "note", "component": "TextField", "label": "Note", "value": at("/note")}),
        ];
        let paths = ["name", "ok", "pick", "many", "when", "note"];
        // The context's own order is another one.
        let context: serde_json::Map<String, Value> = paths
            .iter()
            .rev()
            .map(|p| ((*p).to_owned(), at(&format!("/{p}"))))
            .collect();
        parts.extend(button("go", "Save", context.into()));
        let form = column(&["name", "ok", "pick", "many", "when", "note", "go"], parts);
        let given = |when: &str| json!({"name": "Ann", "ok": true, "pick": ["l", "s"], "many": 7.0, "when": when, "note": ""});
        let data = json!({"labels": {"name": "Your name"}});
        for when in ["2026-12-31T14:30:00.000", "2026-12-31T13:30:00.000Z"] {
            assert_eq!(
                answer(&form, &data, "go", given(when)),
                "Your name=Ann;Agree=Yes;Sizes=Small, Large;Count=7;When=2026-12-31 14:30;Note=left empty|",
                "{when}"
            );
        }
    }

    #[test]
    fn a_date_or_a_time_alone() {
        for (flags, value, text) in [
            (json!({"enableDate": true}), "2026-12-31", "2026-12-31"),
            (json!({}), "2026-12-31", "2026-12-31"),
            (json!({"enableTime": true}), "14:30:00", "14:30"),
            // The input shows what it cannot read as it is.
            (json!({}), "next week", "next week"),
            (json!({}), "", "left empty"),
        ] {
            let mut input = json!({"id": "d", "component": "DateTimeInput", "value": at("/d")});
            input
                .as_object_mut()
                .unwrap()
                .extend(flags.as_object().unwrap().clone());
            let mut parts = vec![input];
            parts.extend(button("go", "Save", json!({"d": at("/d")})));
            let form = column(&["d", "go"], parts);
            assert_eq!(
                answer(&form, &json!({}), "go", json!({"d": value})),
                format!("{text}|")
            );
        }
    }

    #[test]
    fn approve_and_reject_over_one_field_show_which() {
        let mut parts = vec![
            json!({"id": "note", "component": "TextField", "label": "Note", "value": at("/note")}),
        ];
        parts.extend(button(
            "yes",
            "Approve",
            json!({"note": at("/note"), "ok": true}),
        ));
        parts.extend(button(
            "no",
            "Reject",
            json!({"note": at("/note"), "ok": false}),
        ));
        let form = column(&["note", "yes", "no"], parts);
        assert_eq!(
            answer(
                &form,
                &json!({}),
                "no",
                json!({"note": "too long", "ok": false})
            ),
            "too long|Reject"
        );
    }

    #[test]
    fn same_name_and_context_are_told_apart() {
        let mut parts = button("a", "First", json!({})).to_vec();
        parts.extend(button("b", "Second", json!({})));
        let form = column(&["a", "b"], parts);
        assert_eq!(answer(&form, &json!({}), "b", json!({})), "|Second");
        assert_eq!(answer(&form, &json!({}), "a", json!({})), "|First");
    }

    #[test]
    fn unseen_words_are_left_out() {
        let mut parts = vec![
            json!({"id": "text", "component": "TextField", "label": "T", "value": at("/text")}),
            json!({"id": "check", "component": "CheckBox", "label": "C", "value": at("/check")}),
            json!({"id": "slide", "component": "Slider", "label": "S", "value": at("/slide")}),
            json!({"id": "pick", "component": "ChoicePicker", "label": "P", "value": at("/pick"),
                   "options": [{"label": "A", "value": "a"}]}),
            json!({"id": "called", "component": "TextField", "label": "F",
                   "value": {"@call": "formatString", "args": {"value": "UNSEEN"}}}),
        ];
        parts.extend(button(
            "go",
            "Save",
            json!({"literal": "UNSEEN", "call": {"@call": "formatString", "args": {"value": "UNSEEN"}},
                   "object": {"deep": at("/text")}, "nofield": at("/hidden"), "text": at("/text"),
                   "check": at("/check"), "slide": at("/slide"), "pick": at("/pick")}),
        ));
        let form = column(&["text", "check", "slide", "pick", "called", "go"], parts);
        let x = answer(
            &form,
            &json!({}),
            "go",
            json!({"literal": "UNSEEN", "call": "UNSEEN", "object": {"deep": "UNSEEN"}, "nofield": "UNSEEN",
                   "text": {"a": "UNSEEN"}, "check": "UNSEEN", "slide": "UNSEEN", "pick": ["UNSEEN"]}),
        );
        // The slider is at its minimum and the picker shows nothing chosen; the other inputs show nothing they could
        // have been given.
        assert_eq!(x, "S=0;P=left empty|");
    }

    /// An option whose label cannot be read says more than the chat can: the picker is left out.
    #[test]
    fn a_choice_without_a_readable_label_is_left_out() {
        let mut parts = vec![
            json!({"id": "pick", "component": "ChoicePicker", "value": at("/pick"),
            "options": [{"label": {"@call": "formatString", "args": {}}, "value": "raw"}]}),
        ];
        parts.extend(button("go", "Save", json!({"pick": at("/pick")})));
        let form = column(&["pick", "go"], parts);
        assert_eq!(
            answer(&form, &json!({}), "go", json!({"pick": ["raw"]})),
            "|Save"
        );
    }

    #[test]
    fn a_field_in_a_list_template_is_left_out() {
        let mut parts = vec![
            json!({"id": "list", "component": "List", "children": {"componentId": "item", "path": "/items"}}),
            json!({"id": "item", "component": "TextField", "label": "Item", "value": at("/note")}),
        ];
        parts.extend(button("go", "Save", json!({"note": at("/note")})));
        let form = column(&["list", "go"], parts);
        assert_eq!(
            answer(&form, &json!({}), "go", json!({"note": "x"})),
            "|Save"
        );
    }

    #[test]
    fn an_untouched_field_in_a_tab_or_modal_is_left_out() {
        let holders = [
            json!({"id": "holder", "component": "Tabs", "tabs": [{"title": "One", "child": "box"}]}),
            json!({"id": "holder", "component": "Modal", "trigger": "more", "content": "box"}),
        ];
        for holder in holders {
            let mut parts = vec![
                holder,
                json!({"id": "more", "component": "Text", "text": "More"}),
                json!({"id": "box", "component": "Card", "child": "note"}),
                json!({"id": "note", "component": "TextField", "label": "Note", "value": at("/note")}),
            ];
            parts.extend(button("go", "Save", json!({"note": at("/note")})));
            let form = column(&["holder", "go"], parts);
            let data = json!({"note": "PREFILLED"});
            assert_eq!(
                answer(&form, &data, "go", json!({"note": "PREFILLED"})),
                "|Save"
            );
            assert_eq!(answer(&form, &data, "go", json!({"note": "mine"})), "mine|");
            assert_eq!(
                answer(&form, &json!({}), "go", json!({"note": null})),
                "|Save"
            );
        }
    }

    /// Each surface puts `hunter2` in the obscured field's data, in the answer and in one more place that shows it.
    #[test]
    fn secrets_stay_out() {
        let obscured = |path: &str| {
            json!({"id": "pw", "component": "TextField", "label": "Password", "variant": "obscured",
                   "value": at(path)})
        };
        let plain = |id: &str, path: &str| json!({"id": id, "component": "TextField", "label": "Plain", "value": at(path)});
        let text = |id: &str, path: &str| json!({"id": id, "component": "Text", "text": at(path)});
        let prefilled = json!({"form": {"pw": "hunter2"}, "a/b": "hunter2", "pw": "hunter2", "items": [{"pw": "hunter2"}]});
        let cases: Vec<(&str, &str, Vec<Value>, &str)> = vec![
            ("alone", "/form/pw", vec![], "Password=entered|"),
            (
                "bound twice",
                "/form/pw",
                vec![plain("twin", "/form/pw")],
                "Password=entered|",
            ),
            (
                "the parent's path",
                "/form/pw",
                vec![text("t", "/form"), plain("twin", "/form")],
                "Password=entered;Plain=entered|",
            ),
            (
                "escapes",
                "/a~1b",
                vec![text("t", "/a~1b")],
                "Password=entered|",
            ),
            (
                "a trailing slash",
                "/form/pw/",
                vec![text("t", "/form/pw"), text("u", "//form/pw")],
                "Password=entered|",
            ),
            (
                "a text",
                "/form/pw",
                vec![text("t", "/form/pw")],
                "Password=entered|",
            ),
            (
                "a label",
                "/form/pw",
                vec![
                    json!({"id": "named", "component": "TextField", "label": at("/form/pw"), "value": at("/other")}),
                ],
                "Password=entered;left empty|",
            ),
            (
                "an option's label",
                "/form/pw",
                vec![
                    json!({"id": "named", "component": "ChoicePicker", "label": "Pick", "value": at("/pick"),
                            "options": [{"label": at("/form/pw"), "value": "o"}]}),
                ],
                "Password=entered|",
            ),
        ];
        for (what, path, more, want) in cases {
            let ids: Vec<String> = more
                .iter()
                .map(|c| c["id"].as_str().unwrap().to_owned())
                .collect();
            let mut children = vec!["pw"];
            children.extend(ids.iter().map(String::as_str));
            children.push("go");
            let mut parts = vec![obscured(path)];
            parts.extend(more);
            parts.extend(button(
                "go",
                "Save",
                json!({"pw": at(path), "form": at("/form"), "other": at("/other"), "pick": at("/pick")}),
            ));
            let form = column(&children, parts);
            let context =
                json!({"pw": "hunter2", "form": {"pw": "hunter2"}, "other": "", "pick": ["o"]});
            let x = exchange(&form, &prefilled, Some(&tap("go", context)));
            assert!(!x.to_string().contains("hunter2"), "{what}: {x}");
            assert_eq!(x["question"], "Asked a question", "{what}");
            assert_eq!(shown(&x), want, "{what}");
            let dismissed = exchange(&form, &prefilled, None);
            assert!(
                !dismissed.to_string().contains("hunter2"),
                "{what}: {dismissed}"
            );
        }

        // An obscured field that is not on screen, and one in a list template with a relative path.
        let twin = obscured("/form/pw");
        let hidden_twin = |more: Vec<Value>, shown: &str| {
            let mut parts = vec![plain("twin", shown), text("t", shown)];
            parts.extend(more);
            parts.extend(button("go", "Save", json!({"pw": at(shown)})));
            column(&["twin", "t", "list", "go"], parts)
        };
        let list = json!({"id": "list", "component": "List", "children": {"componentId": "pw", "path": "/items"}});
        for (form, want) in [
            (hidden_twin(vec![twin], "/form/pw"), "Plain=entered|"),
            (
                hidden_twin(vec![obscured("pw"), list], "/items/0/pw"),
                "Plain=entered|",
            ),
            // At the root a relative path is the root's.
            (hidden_twin(vec![obscured("pw")], "/pw"), "Plain=entered|"),
        ] {
            let x = exchange(
                &form,
                &prefilled,
                Some(&tap("go", json!({"pw": "hunter2"}))),
            );
            assert!(!x.to_string().contains("hunter2"), "{x}");
            assert_eq!(shown(&x), want);
        }

        let mut parts = vec![obscured("/pw")];
        parts.extend(button("go", "Save", json!({"pw": at("/pw")})));
        let form = column(&["pw", "go"], parts);
        assert_eq!(
            answer(&form, &json!({}), "go", json!({"pw": ""})),
            "Password=left empty|"
        );
    }

    #[test]
    fn an_icon_button_gets_fixed_words() {
        let form = column(
            &["go"],
            vec![
                json!({"id": "go", "component": "Button", "child": "icon", "action": {"event": {"name": "go"}}}),
                json!({"id": "icon", "component": "Icon", "name": "send"}),
            ],
        );
        assert_eq!(
            answer(&form, &json!({}), "go", json!({})),
            "|Tapped a button"
        );
    }

    #[test]
    fn the_question_falls_back() {
        let mut parts = vec![
            json!({"id": "call", "component": "Text", "text": {"@call": "formatString", "args": {"value": "X"}}}),
            json!({"id": "list", "component": "List", "children": {"componentId": "item", "path": "/items"}}),
            json!({"id": "item", "component": "Text", "text": "item"}),
        ];
        parts.extend(button("go", "Go", json!({})));
        let form = column(&["call", "list", "go"], parts);
        for (title, want) in [
            (Some("Colour"), "Colour"),
            (Some(""), "Asked a question"),
            (None, "Asked a question"),
        ] {
            let stored = stored(&form, &json!({"items": [{}]}), title);
            assert_eq!(
                read("Assistant", &stored, None, AT, &TimeZone::UTC)
                    .unwrap()
                    .question,
                want
            );
        }
    }

    #[test]
    fn the_question_is_its_texts_in_order() {
        let form = column(
            &["a", "b", "again", "n"],
            vec![
                json!({"id": "n", "component": "Text", "text": at("/n")}),
                json!({"id": "a", "component": "Text", "text": "One"}),
                json!({"id": "b", "component": "Text", "text": at("/b")}),
                json!({"id": "again", "component": "Text", "text": at("/b")}),
            ],
        );
        // Data shown twice is told once, so a question is never larger than its surface.
        let x = exchange(&form, &json!({"b": "Two", "n": 3}), None);
        assert_eq!(x["question"], "One\n\nTwo\n\n3");
    }

    #[test]
    fn text_is_cleaned_by_line() {
        let long = format!("La\u{202E}bel\r\nsecond {}", "x".repeat(200));
        let mut parts = vec![
            json!({"id": "q", "component": "Text", "text": "Is\u{202E} it\r\nso?"}),
            json!({"id": "a", "component": "TextField", "label": long, "value": at("/a")}),
            json!({"id": "b", "component": "TextField", "label": "B", "value": at("/b")}),
        ];
        parts.extend(button("go", "Save", json!({"a": at("/a"), "b": at("/b")})));
        let form = column(&["q", "a", "b", "go"], parts);
        let x = exchange(
            &form,
            &json!({}),
            Some(&tap(
                "go",
                json!({"a": "on\u{202E}e\r\ntwo\rthree", "b": "b"}),
            )),
        );
        assert_eq!(x["question"], "Is\u{FFFD} it\nso?");
        let field = &x["answer"]["fields"][0];
        assert_eq!(field["value"], "on\u{FFFD}e\ntwo\nthree");
        let label = field["label"].as_str().unwrap();
        assert!(label.starts_with("La\u{FFFD}bel second x"), "{label}");
        assert_eq!(label.chars().count(), MAX_TITLE_CHARS);
    }

    #[test]
    fn a_dismissal_has_no_answer() {
        assert_eq!(
            exchange(&ask_user(), &json!({"value": ""}), None),
            json!({"asker": "Assistant", "question": "Which colour?", "atMs": AT})
        );
    }

    #[test]
    fn a_visible_field_speaks_for_a_value_also_in_a_tab() {
        let picker = |id: &str, label: &str, option: &str| {
            json!({"id": id, "component": "ChoicePicker", "label": label, "value": at("/pick"),
                   "options": [{"label": option, "value": "a"}]})
        };
        let mut parts = vec![
            json!({"id": "tabs", "component": "Tabs", "tabs": [{"title": "One", "child": "hidden"}]}),
            picker("hidden", "UNSEEN", "UNSEEN"),
            picker("shown", "Pick", "Apple"),
            json!({"id": "note", "component": "TextField", "label": "Note", "value": at("/note")}),
        ];
        parts.extend(button(
            "go",
            "Save",
            json!({"pick": at("/pick"), "note": at("/note")}),
        ));
        let form = column(&["tabs", "shown", "note", "go"], parts);
        assert_eq!(
            answer(&form, &json!({}), "go", json!({"pick": ["a"], "note": "n"})),
            "Pick=Apple;Note=n|"
        );
    }

    #[test]
    fn a_tab_or_modal_under_a_button_does_not_name_it() {
        let form = column(
            &["go"],
            vec![
                json!({"id": "go", "component": "Button", "child": "box", "action": {"event": {"name": "go"}}}),
                json!({"id": "box", "component": "Column", "children": ["save", "tabs", "modal"]}),
                json!({"id": "save", "component": "Text", "text": "Save"}),
                json!({"id": "tabs", "component": "Tabs", "tabs": [{"title": "One", "child": "in_tab"}]}),
                json!({"id": "in_tab", "component": "Text", "text": "UNSEEN"}),
                json!({"id": "modal", "component": "Modal", "trigger": "more", "content": "in_modal"}),
                json!({"id": "more", "component": "Text", "text": "now"}),
                json!({"id": "in_modal", "component": "Text", "text": "UNSEEN"}),
            ],
        );
        assert_eq!(answer(&form, &json!({}), "go", json!({})), "|Save now");
    }

    /// As the renderer draws it: no number is the minimum, and a number outside the range is at its end.
    #[test]
    fn a_slider_shows_a_number_of_its_range() {
        for (range, value, text) in [
            (json!({}), json!(null), "0"),
            (json!({"min": 5}), json!(null), "5"),
            (json!({"min": 5}), json!("UNSEEN"), "5"),
            (json!({}), json!(250), "100"),
            (json!({"min": -5, "max": 5}), json!(-9.5), "-5"),
            (json!({"max": 10}), json!(2.5), "2.5"),
            // A maximum under the minimum is the minimum.
            (json!({"min": 8, "max": 3}), json!(1), "8"),
            (
                json!({"min": at("/low"), "max": at("/none")}),
                json!(1),
                "20",
            ),
        ] {
            let mut slider = json!({"id": "s", "component": "Slider", "value": at("/s")});
            slider
                .as_object_mut()
                .unwrap()
                .extend(range.as_object().unwrap().clone());
            let mut parts = vec![slider];
            parts.extend(button("go", "Save", json!({"s": at("/s")})));
            let form = column(&["s", "go"], parts);
            assert_eq!(
                answer(&form, &json!({"low": 20}), "go", json!({"s": value})),
                format!("{text}|"),
                "{range} {value}"
            );
        }
    }

    #[test]
    fn a_cycle_ends() {
        let mut parts = button("go", "Go", json!({})).to_vec();
        parts.push(json!({"id": "q", "component": "Text", "text": "Why?"}));
        let form = column(&["root", "q", "go"], parts);
        assert_eq!(exchange(&form, &json!({}), None)["question"], "Why?");
    }

    /// Many inputs over one long value do not repeat it, so an entry stays about as large as its dialog.
    #[test]
    fn a_value_shown_twice_is_told_once() {
        let long = "x".repeat(16 * 1024);
        let ids: Vec<String> = (0..300).map(|i| format!("f{i}")).collect();
        let mut parts: Vec<Value> = ids
            .iter()
            .map(|id| json!({"id": id, "component": "TextField", "label": "L", "value": at("/v")}))
            .collect();
        parts.extend(button("go", "Go", json!({"v": at("/v")})));
        let mut children: Vec<&str> = ids.iter().map(String::as_str).collect();
        children.push("go");
        let x = exchange(
            &column(&children, parts),
            &json!({}),
            Some(&tap("go", json!({"v": long}))),
        );
        assert!(x.to_string().len() < 20 * 1024);
    }

    #[test]
    fn a_button_is_a_component_with_an_event() {
        let surface = ask_user();
        assert!(is_button(&surface, "send"));
        for id in ["question", "send_label", "field", "nothing", ""] {
            assert!(!is_button(&surface, id), "{id}");
        }
        let calls = json!([{"id": "root", "component": "Button", "action": {"functionCall": {"@call": "openUrl"}}}]);
        assert!(!is_button(&calls, "root"));
        for action in [
            json!({"name": "go", "context": {}}),
            tap("question", json!({})),
        ] {
            assert!(read(
                "Assistant",
                &stored(&surface, &json!({}), None),
                Some(&action),
                AT,
                &TimeZone::UTC
            )
            .is_err());
        }
    }
}
