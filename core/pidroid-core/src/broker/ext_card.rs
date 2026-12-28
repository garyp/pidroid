//! What an extension says about a permission of its own (design
//! `docs/superpowers/specs/2026-12-28-extension-permission-paths-design.md`, sections 3 and 5): the
//! `card` argument of a request on a path below `/ext/<extension>`, `{title, rows: [[label,
//! value]], covers?, listed?, wider?: {path, name, covers, listed}}`.
//!
//! The words are the extension's, so a card shows them as the tool's. They decide nothing but
//! what `wider` lets a lasting answer reach: a parent of the request's own path.

use serde_json::{json, Map, Value};

use super::capability::{card_unsafe, is_identifier};
use super::path::{self, Match, ResourcePath};
use super::request::RequestError;

/// The argument that holds the card.
pub(super) const ARG: &str = "card";

const MAX_TITLE: usize = 80;
const MAX_COVERS: usize = 200;
/// Most characters of the line Settings lists a permission under. It is stored as the grant's
/// label, so it is within [`MAX_LABEL_CHARS`](super::grants::MAX_LABEL_CHARS).
const MAX_LISTED: usize = 200;
const MAX_WIDER_NAME: usize = 40;
const MAX_ROWS: usize = 20;
const MAX_LABEL: usize = 40;
/// Room for a web address shown whole: 2,000 characters as a tool takes it, each up to 12
/// once percent-encoded. An address can carry data, so a card never cuts one.
const MAX_VALUE: usize = 25_000;
/// Most characters of all the card's text together: room for five such addresses.
const MAX_TOTAL: usize = 130_000;

/// What a card says about an extension's own permission.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtCard {
    /// What the call does.
    pub title: String,
    /// Labelled details: `(label, value)`.
    pub rows: Vec<(String, String)>,
    /// What a lasting answer for exactly this path reaches.
    pub covers: Option<String>,
    /// The line Settings lists such an answer under; the title when the extension gives none.
    pub listed: String,
    /// A second scope a lasting answer may take.
    pub wider: Option<Wider>,
}

/// The wider scope of an [`ExtCard`]: `path` and everything below it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wider {
    /// A parent of the request's path.
    pub path: ResourcePath,
    /// Completes "Allow …": "all past conversations". Starts with "all ", so that no button
    /// with it reads as one of PiDroid's own.
    pub name: String,
    pub covers: String,
    /// As [`ExtCard::listed`].
    pub listed: String,
}

/// Whether `ext` may name the extension that owns a path: an identifier that is a path segment.
pub(crate) fn is_ext(ext: &str) -> bool {
    is_identifier(ext) && ext != "." && ext != ".."
}

/// Whether `key` is a key of a manifest's `named:<key>` item: 1-40 characters of `[a-z0-9-]`.
pub(crate) fn is_key(key: &str) -> bool {
    (1..=40).contains(&key.len())
        && key
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn bad(msg: impl Into<String>) -> RequestError {
    RequestError(msg.into())
}

/// Characters that draw as nothing without being spaces or format characters.
const BLANK: [char; 5] = ['\u{115f}', '\u{1160}', '\u{2800}', '\u{3164}', '\u{ffa0}'];

/// Whether `s` is only spaces and characters that draw as nothing.
fn blank(s: &str) -> bool {
    s.chars().all(|c| c.is_whitespace() || BLANK.contains(&c))
}

/// `v` as text a card can show: 1 to `max` characters, not all spaces or blanks, none of them
/// [card-unsafe](card_unsafe).
fn text(what: &str, v: Option<&Value>, max: usize) -> Result<String, RequestError> {
    v.and_then(Value::as_str)
        .filter(|s| {
            (1..=max).contains(&s.chars().count()) && !blank(s) && !s.chars().any(card_unsafe)
        })
        .map(str::to_owned)
        .ok_or_else(|| {
            bad(format!(
                "a permission's {what} is 1 to {max} characters with no control or format \
                 character"
            ))
        })
}

fn row(v: &Value) -> Result<(String, String), RequestError> {
    match v.as_array().map(Vec::as_slice) {
        Some([label, value]) => Ok((
            text("row label", Some(label), MAX_LABEL)?,
            text("row value", Some(value), MAX_VALUE)?,
        )),
        _ => Err(bad("a permission's row is a label and a value")),
    }
}

/// `v` as an object with no key but `keys`.
fn fields<'a>(
    what: &str,
    v: &'a Value,
    keys: &[&str],
) -> Result<&'a Map<String, Value>, RequestError> {
    let m = v
        .as_object()
        .ok_or_else(|| bad(format!("{what} is an object")))?;
    match m.keys().find(|k| !keys.contains(&k.as_str())) {
        Some(k) => Err(bad(format!(
            "{what} has {}, not {:?}",
            keys.join(", "),
            k.chars().take(64).collect::<String>()
        ))),
        None => Ok(m),
    }
}

impl Wider {
    fn parse(v: &Value, at: &ResourcePath) -> Result<Self, RequestError> {
        let m = fields(
            "a permission's wider scope",
            v,
            &["path", "name", "covers", "listed"],
        )?;
        let path = m
            .get("path")
            .and_then(Value::as_str)
            .and_then(|p| path::parse(p).ok())
            .filter(|p| p != at && path::covers(p, Match::Prefix, at))
            .ok_or_else(|| {
                bad(format!(
                    "a permission's wider scope is a path above {at}, which has no address"
                ))
            })?;
        let name = text("wider name", m.get("name"), MAX_WIDER_NAME)?;
        if name.strip_prefix("all ").is_none_or(blank) {
            return Err(bad(
                "a permission's wider name is \"all \" and what it covers",
            ));
        }
        Ok(Self {
            path,
            name,
            covers: text("wider covers", m.get("covers"), MAX_COVERS)?,
            listed: text("wider listed", m.get("listed"), MAX_LISTED)?,
        })
    }
}

impl ExtCard {
    /// The `card` argument of a request on `at`, an `ext` path.
    pub(super) fn parse(v: &Value, at: &ResourcePath) -> Result<Self, RequestError> {
        let m = fields(
            "a permission's card",
            v,
            &["title", "rows", "covers", "listed", "wider"],
        )?;
        let title = text("title", m.get("title"), MAX_TITLE)?;
        let rows = m
            .get("rows")
            .and_then(Value::as_array)
            .filter(|r| r.len() <= MAX_ROWS)
            .ok_or_else(|| {
                bad(format!(
                    "a permission's rows are at most {MAX_ROWS} [label, value] pairs"
                ))
            })?
            .iter()
            .map(row)
            .collect::<Result<Vec<_>, _>>()?;
        let covers = match m.get("covers") {
            None => None,
            v => Some(text("covers", v, MAX_COVERS)?),
        };
        let listed = match m.get("listed") {
            None => title.clone(),
            v => text("listed", v, MAX_LISTED)?,
        };
        let wider = m.get("wider").map(|v| Wider::parse(v, at)).transpose()?;
        let card = Self {
            title,
            rows,
            covers,
            listed,
            wider,
        };
        if card.texts().map(|s| s.chars().count()).sum::<usize>() > MAX_TOTAL {
            return Err(bad(format!(
                "a permission's text is at most {MAX_TOTAL} characters in all"
            )));
        }
        Ok(card)
    }

    /// Every text of the card.
    fn texts(&self) -> impl Iterator<Item = &String> {
        [&self.title, &self.listed]
            .into_iter()
            .chain(&self.covers)
            .chain(self.rows.iter().flat_map(|(l, v)| [l, v]))
            .chain(
                self.wider
                    .iter()
                    .flat_map(|w| [&w.name, &w.covers, &w.listed]),
            )
    }

    /// The stored argument, which [`ExtCard::parse`] reads back as this card.
    pub(super) fn to_value(&self) -> Value {
        let mut v = json!({
            "listed": self.listed,
            "rows": self.rows,
            "title": self.title,
        });
        if let Some(covers) = &self.covers {
            v["covers"] = json!(covers);
        }
        if let Some(w) = &self.wider {
            v["wider"] = json!({
                "covers": w.covers,
                "listed": w.listed,
                "name": w.name,
                "path": w.path.as_str(),
            });
        }
        v
    }
}
