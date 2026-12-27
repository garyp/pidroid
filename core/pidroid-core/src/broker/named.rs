//! A permission an extension names (design
//! `docs/superpowers/specs/2026-12-27-extension-permissions-design.md`): the `named` argument of
//! an always-ask `call`, `{key, title, rows: [[label, value]], covers?}`.
//!
//! On a `net` request the permission is (address, extension, key); with no resource it is
//! `call /ext/<extension>/<key>`. The key and the text are the extension's; the extension's name
//! is Rust's, derived from the tool that asks, so a request from the runtime that names one is
//! refused. The stored form of a request holds it as `ext`, beside the extension's fields.

use serde_json::{json, Map, Value};

use super::capability::{card_unsafe, is_identifier};
use super::request::RequestError;

/// The argument of a request that names a permission.
pub(super) const ARG: &str = "named";

/// The field of a stored `named` argument that holds the extension.
const EXT: &str = "ext";

const MAX_KEY: usize = 40;
const MAX_TITLE: usize = 80;
const MAX_COVERS: usize = 200;
const MAX_ROWS: usize = 20;
const MAX_LABEL: usize = 40;
/// Room for a web address shown whole: 2,000 characters as a tool takes it, each up to 12
/// once percent-encoded. An address can carry data, so a card never cuts one.
const MAX_VALUE: usize = 25_000;
/// Most characters of a title, `covers` and every row's label and value together: room for
/// five such addresses.
const MAX_TOTAL: usize = 130_000;

/// A named permission as a request carries it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Named {
    /// The extension whose permission it is.
    pub ext: String,
    pub key: String,
    /// What the extension calls it.
    pub title: String,
    /// What this request does, as the extension says it: `(label, value)`.
    pub rows: Vec<(String, String)>,
    /// What the extension says a lasting allow covers.
    pub covers: Option<String>,
}

/// Whether `key` may name a permission: 1-40 characters of `[a-z0-9-]`.
pub(crate) fn is_key(key: &str) -> bool {
    (1..=MAX_KEY).contains(&key.len())
        && key
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// Whether `ext` may name the extension of a permission: an identifier that is a path segment,
/// so it holds no `:` and no `/`.
pub(crate) fn is_ext(ext: &str) -> bool {
    is_identifier(ext) && ext != "." && ext != ".."
}

fn bad(msg: impl Into<String>) -> RequestError {
    RequestError(msg.into())
}

/// Characters that draw as nothing without being spaces or format characters.
const BLANK: [char; 5] = ['\u{115f}', '\u{1160}', '\u{2800}', '\u{3164}', '\u{ffa0}'];

/// `v` as text a card can show: 1 to `max` characters, not all spaces or blanks, none of them
/// [card-unsafe](card_unsafe).
fn text(what: &str, v: Option<&Value>, max: usize) -> Result<String, RequestError> {
    v.and_then(Value::as_str)
        .filter(|s| {
            (1..=max).contains(&s.chars().count())
                && !s.chars().all(|c| c.is_whitespace() || BLANK.contains(&c))
                && !s.chars().any(card_unsafe)
        })
        .map(str::to_owned)
        .ok_or_else(|| {
            bad(format!(
                "a named permission's {what} is 1 to {max} characters with no control or format \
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
        _ => Err(bad("a named permission's row is a label and a value")),
    }
}

impl Named {
    /// The argument of a request from the runtime, which holds no `ext`: it is `ext`, the
    /// extension Rust found for the asking tool, and there is no permission without one.
    pub(super) fn from_wire(v: &Value, ext: Option<&str>) -> Result<Self, RequestError> {
        if v.as_object().is_some_and(|m| m.contains_key(EXT)) {
            return Err(bad("a named permission does not name its extension"));
        }
        let ext = ext.ok_or_else(|| bad("only an extension's tool names a permission"))?;
        let mut m = v
            .as_object()
            .cloned()
            .ok_or_else(|| bad("a named permission is an object"))?;
        m.insert(EXT.into(), Value::String(ext.to_owned()));
        Self::from_stored(&Value::Object(m))
    }

    /// The argument as a request stores it.
    pub(super) fn from_stored(v: &Value) -> Result<Self, RequestError> {
        let m: &Map<String, Value> = v
            .as_object()
            .ok_or_else(|| bad("a named permission is an object"))?;
        if let Some(k) = m
            .keys()
            .find(|k| !matches!(k.as_str(), EXT | "key" | "title" | "rows" | "covers"))
        {
            return Err(bad(format!(
                "a named permission has a key, title, rows and covers, not {:?}",
                k.chars().take(64).collect::<String>()
            )));
        }
        let ext = m
            .get(EXT)
            .and_then(Value::as_str)
            .filter(|e| is_ext(e))
            .ok_or_else(|| bad("a named permission's extension has no name a grant can hold"))?;
        let key = m
            .get("key")
            .and_then(Value::as_str)
            .filter(|k| is_key(k))
            .ok_or_else(|| {
                bad(format!(
                    "a named permission's key is 1 to {MAX_KEY} characters of [a-z0-9-]"
                ))
            })?;
        let title = text("title", m.get("title"), MAX_TITLE)?;
        let rows = m
            .get("rows")
            .and_then(Value::as_array)
            .filter(|r| r.len() <= MAX_ROWS)
            .ok_or_else(|| {
                bad(format!(
                    "a named permission's rows are at most {MAX_ROWS} [label, value] pairs"
                ))
            })?
            .iter()
            .map(row)
            .collect::<Result<Vec<_>, _>>()?;
        let covers = match m.get("covers") {
            None => None,
            v => Some(text("covers", v, MAX_COVERS)?),
        };
        let total: usize = std::iter::once(&title)
            .chain(&covers)
            .chain(rows.iter().flat_map(|(l, v)| [l, v]))
            .map(|s| s.chars().count())
            .sum();
        if total > MAX_TOTAL {
            return Err(bad(format!(
                "a named permission's text is at most {MAX_TOTAL} characters in all"
            )));
        }
        Ok(Self {
            ext: ext.to_owned(),
            key: key.to_owned(),
            title,
            rows,
            covers,
        })
    }

    /// The stored argument.
    pub(super) fn to_value(&self) -> Value {
        let mut v = json!({
            "ext": self.ext,
            "key": self.key,
            "rows": self.rows,
            "title": self.title,
        });
        if let Some(covers) = &self.covers {
            v["covers"] = Value::String(covers.clone());
        }
        v
    }
}
