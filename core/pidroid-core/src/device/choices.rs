//! The generic picker's list (Phase 6a Task 7; design "The generic picker", "The data
//! format"; B13, B21; P31; Values "Picker schema", "Option title"): Rust calls a source's
//! choices op through Kotlin itself and turns the reply into the card's choices, and builds the
//! MCP form-elicitation schema the card stores (spec revision 2026-07-28,
//! `client/elicitation.mdx`, "Multi-select enum (with titles)").

use std::sync::Arc;

use serde_json::{json, Value};

use super::decl::{ResultDecl, Sources};
use super::kinds::{cut, one_line};
use super::{call_checked, Device, DeviceError};
use crate::broker::{Choice, ChoiceSource};

/// Longest label or detail on an option, in characters (Values "Option title").
pub const OPTION_PART_CHARS: usize = 100;

/// An option's label, when it differs from its title (a detail follows it): the grant's
/// `label` (B21), kept in the schema beside the title it is part of. The elicitation schema has
/// no field for it; clients ignore an unknown keyword.
pub const LABEL_KEY: &str = "x-label";

/// A [`ChoiceSource`] over the device: each source's choices op, run with no arguments.
pub struct DeviceChoices {
    pub device: Arc<dyn Device>,
    pub sources: &'static Sources,
}

impl ChoiceSource for DeviceChoices {
    /// The items `source`'s choices op lists: its reply checked whole against the op's result
    /// contract ([`super::result::check_reply`], P8), the entries at the list's `pointer`;
    /// each entry's `id` (a decimal id; an entry without one is left out), `label` and `detail`
    /// read at their JSON Pointers, on one line, card-safe and cut; `preselect` applied (every
    /// pointer equal to its value); duplicate ids dropped (the first kept); at most the list's
    /// `maxRows`. `maxPick` limits one answer, not this list (final review I1): the broker
    /// drops the covered items first and caps the default ticks. An empty label and detail
    /// show the id. Not rate-counted, not audited (H19).
    fn list(&self, source: &str) -> Result<Vec<Choice>, String> {
        let fail = |e: DeviceError| e.to_host_error();
        let unsupported = || {
            fail(DeviceError::Unsupported {
                source: source.to_owned(),
            })
        };
        let src = self.sources.get(source).ok_or_else(unsupported)?;
        let choices = src.choices.as_ref().ok_or_else(unsupported)?;
        let (name, op) = src
            .ops
            .get_key_value(choices.op.as_str())
            .ok_or_else(unsupported)?;
        let ResultDecl::Json {
            list: Some(list), ..
        } = &op.result
        else {
            return Err(unsupported());
        };
        let reply =
            call_checked(self.device.as_ref(), src, name, op, &json!({}), None).map_err(fail)?;
        let entries = reply
            .pointer(&list.pointer)
            .and_then(Value::as_array)
            .ok_or_else(|| fail(DeviceError::failed("the list has no entries")))?;
        let text = |entry: &Value, pointer: &str| {
            let s = entry.pointer(pointer).and_then(Value::as_str).unwrap_or("");
            cut(one_line(s).trim(), OPTION_PART_CHARS)
        };
        let mut out: Vec<Choice> = Vec::new();
        let max_rows = list.max_rows.unwrap_or(usize::MAX);
        for entry in entries {
            if out.len() == max_rows {
                break;
            }
            let Some(id) = entry.pointer(&choices.id).and_then(Value::as_str) else {
                continue;
            };
            if super::kinds::decimal_id(id).is_err() || out.iter().any(|c| c.id == id) {
                continue;
            }
            let label = text(entry, &choices.label);
            let detail = choices
                .detail
                .as_deref()
                .map(|p| text(entry, p))
                .unwrap_or_default();
            let title = match (label.is_empty(), detail.is_empty()) {
                (false, false) => format!("{label} · {detail}"),
                (false, true) => label.clone(),
                (true, false) => detail,
                (true, true) => id.to_owned(),
            };
            let preselected = choices
                .preselect
                .iter()
                .all(|(pointer, want)| entry.pointer(pointer) == Some(want));
            out.push(Choice {
                id: id.to_owned(),
                label: if label.is_empty() {
                    id.to_owned()
                } else {
                    label
                },
                title,
                preselected,
            });
        }
        Ok(out)
    }
}

/// The picker's MCP form-elicitation request schema (Values "Picker schema"; B13): one
/// required property `items`, an array titled `title` of 1 to `max_pick` ids, each one of the
/// `uncovered` items (`{const, title}`, and [`LABEL_KEY`] when the label is not the whole
/// title), `default` the ids ticked at first (at most `max_pick`, which the caller ensures).
/// The list may offer more than `max_pick` items; `max_pick` limits one answer.
pub fn elicitation_schema(
    title: &str,
    uncovered: &[Choice],
    default: &[String],
    max_pick: usize,
) -> Value {
    let options: Vec<Value> = uncovered
        .iter()
        .map(|c| {
            let mut o = json!({ "const": c.id, "title": c.title });
            if c.label != c.title {
                o[LABEL_KEY] = json!(c.label);
            }
            o
        })
        .collect();
    json!({
        "type": "object",
        "properties": {
            "items": {
                "type": "array",
                "title": title,
                "minItems": 1,
                "maxItems": max_pick,
                "items": { "anyOf": options },
                "default": default,
            }
        },
        "required": ["items"],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn choice(id: &str, title: &str, label: &str) -> Choice {
        Choice {
            id: id.into(),
            title: title.into(),
            label: label.into(),
            preselected: false,
        }
    }

    #[test]
    fn schema_shape() {
        let v = elicitation_schema(
            "Pick",
            &[choice("1", "A · x", "A"), choice("2", "B", "B")],
            &["2".into()],
            3,
        );
        assert_eq!(
            v,
            json!({
                "type": "object",
                "properties": {"items": {
                    "type": "array", "title": "Pick", "minItems": 1, "maxItems": 3,
                    "items": {"anyOf": [
                        {"const": "1", "title": "A · x", "x-label": "A"},
                        {"const": "2", "title": "B"},
                    ]},
                    "default": ["2"],
                }},
                "required": ["items"],
            })
        );
    }
}
