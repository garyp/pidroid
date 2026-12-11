//! A2UI checks in Rust (plan 1d Task 3, as left by Task R): the shape checks behind every
//! pinned surface ([`validate_components`]) and A2UI `updateDataModel` semantics, with size,
//! depth and pointer limits, for data refreshes ([`apply_pointer`]).
//!
//! Rust does not check components against the catalog's schemas (owner, 2026-11-27): agent
//! payloads are validated in JS with `@a2ui/agent`'s `validatePayload`, and the Flutter
//! renderer refuses what its catalog does not know. A stored (pinned) surface renders with
//! `ValidationConfig.strict`; wire messages (inline surfaces and every tool view, installed
//! extensions' included) render with `SurfaceView`'s wire config (`ui/lib/home/surface_view.dart`
//! `_wireConfig`: orphan components, dangling references and a missing root allowed, as
//! upstream does for an agent's payload).

use std::collections::{BTreeMap, HashSet};
use std::sync::{Arc, LazyLock};

use serde::Deserialize;
use serde_json::{Map, Value};

use crate::ext::ExtensionVersion;
use crate::ui::api::types::UiToolView;

/// The built-ins' tool views (spec §7.6), as `runtime-js/build.mjs` writes them after checking
/// each view's components with `@a2ui/agent`'s `validatePayload`: `{"<ext>@<ver>": {"<tool>":
/// view}}`. `tests/tool_views.rs` checks each with [`check_tool_view`].
pub const TOOL_VIEWS: &str = include_str!("../../../runtime-js/dist/tool-views.json");

/// The icons a tool view may name.
pub const TOOL_VIEW_ICONS: [&str; 11] = [
    "file", "search", "web", "share", "open", "bell", "ui", "tool", "key", "code", "event",
];

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ToolViewDecl {
    display_name: String,
    icon: String,
    summary: String,
    #[serde(default)]
    components: Option<Value>,
}

/// The longest tool view `displayName`, in characters.
pub const MAX_DISPLAY_NAME_CHARS: usize = 64;

/// Checks one tool view (spec §7.6; a `pidroid.toolViews` value): only the keys `displayName`
/// (1 to [`MAX_DISPLAY_NAME_CHARS`] characters), `icon` (one of [`TOOL_VIEW_ICONS`]), `summary` (a string whose `{…}`
/// placeholders are each `args.<key>` or `details.<key>`) and `components` (at most
/// [`MAX_SURFACE_BYTES`](crate::surfaces::MAX_SURFACE_BYTES) as JSON, and
/// [`validate_components`]). The error starts with the field it is about. The catalog check of
/// `components` is JS's (`build.mjs` for the built-ins).
pub fn check_tool_view(view: &Value) -> Result<(), String> {
    let v = ToolViewDecl::deserialize(view).map_err(|e| e.to_string())?;
    if v.display_name.is_empty() || v.display_name.chars().count() > MAX_DISPLAY_NAME_CHARS {
        return Err(format!(
            "displayName: {} characters; 1 to {MAX_DISPLAY_NAME_CHARS}",
            v.display_name.chars().count()
        ));
    }
    if !TOOL_VIEW_ICONS.contains(&v.icon.as_str()) {
        return Err(format!(
            "icon: {:?} is not one of {}",
            v.icon,
            TOOL_VIEW_ICONS.join(", ")
        ));
    }
    let mut rest = v.summary.as_str();
    while let Some(i) = rest.find('{') {
        let Some(j) = rest[i..].find('}') else {
            return Err(format!("summary: unclosed placeholder in {:?}", v.summary));
        };
        let p = &rest[i + 1..i + j];
        let key = p
            .strip_prefix("args.")
            .or_else(|| p.strip_prefix("details."));
        if !key.is_some_and(|k| !k.is_empty()) {
            return Err(format!(
                "summary: placeholder {{{p}}} is not {{args.<key>}} or {{details.<key>}}"
            ));
        }
        rest = &rest[i + j + 1..];
    }
    if let Some(c) = &v.components {
        let len = c.to_string().len();
        if len > crate::surfaces::MAX_SURFACE_BYTES {
            return Err(format!(
                "components: {len} bytes; at most {}",
                crate::surfaces::MAX_SURFACE_BYTES
            ));
        }
        validate_components(c).map_err(|e| format!("components: {e}"))?;
    }
    Ok(())
}

/// [`TOOL_VIEWS`] as a list, by extension then tool; parsed once. Empty (and logged) if the
/// embedded file does not parse, which `tests/tool_views.rs` rules out.
pub fn tool_views() -> Arc<Vec<UiToolView>> {
    static VIEWS: LazyLock<Arc<Vec<UiToolView>>> = LazyLock::new(|| {
        Arc::new(parse_tool_views(TOOL_VIEWS).unwrap_or_else(|e| {
            log::error!(target: "pidroid::a2ui", "tool-views.json: {e}");
            Vec::new()
        }))
    });
    VIEWS.clone()
}

fn parse_tool_views(json: &str) -> Result<Vec<UiToolView>, String> {
    let all: BTreeMap<String, BTreeMap<String, ToolViewDecl>> =
        serde_json::from_str(json).map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for (key, views) in all {
        let (ext, ver) = key
            .split_once('@')
            .ok_or_else(|| format!("key {key:?} is not <ext>@<ver>"))?;
        for (tool, v) in views {
            out.push(UiToolView {
                ext: ext.to_owned(),
                ver: ver.to_owned(),
                tool,
                display_name: v.display_name,
                icon: v.icon,
                summary: v.summary,
                components_json: v.components.map(|c| c.to_string()),
                builtin: true,
            });
        }
    }
    Ok(out)
}

/// The tool views of installed versions `versions` (plan 2a Task 9), keyed by each version's
/// name and version as the built-ins' are. Each view goes through [`check_tool_view`] again
/// (P17; the stored manifest was checked at install, and the catalog check of its `components`
/// ran in JS when it was proposed): one that fails is dropped and logged, so its rows get the
/// fallback row and it is never rendered.
pub fn installed_tool_views(versions: &[ExtensionVersion]) -> Vec<UiToolView> {
    let mut out = Vec::new();
    for v in versions {
        let Value::Object(views) = &v.manifest.tool_views else {
            continue;
        };
        for (tool, view) in views {
            if let Err(e) = check_tool_view(view) {
                log::warn!(target: "pidroid::a2ui", "{}@{} view {tool}: {e}", v.name, v.version);
                continue;
            }
            let Ok(d) = ToolViewDecl::deserialize(view) else {
                continue;
            };
            out.push(UiToolView {
                ext: v.name.clone(),
                ver: v.version.clone(),
                tool: tool.clone(),
                display_name: d.display_name,
                icon: d.icon,
                summary: d.summary,
                components_json: d.components.map(|c| c.to_string()),
                builtin: false,
            });
        }
    }
    out
}

/// Longest pointer quoted in a reason, in characters.
const MAX_REASON_CHARS: usize = 300;
/// Longest data-update pointer, in bytes.
pub const MAX_POINTER_BYTES: usize = 1024;
/// Most segments in a data-update pointer.
pub const MAX_POINTER_SEGMENTS: usize = 32;
/// Most nesting levels a pointer's segments plus its value's own depth may add (serde_json
/// reads at most 128 levels back, and the stored data must stay readable).
pub const MAX_UPDATE_DEPTH: usize = 64;
/// Path segments the renderer refuses (web_core's `DataModel`): they would reach a JS
/// object's prototype.
const FORBIDDEN_SEGMENTS: [&str; 3] = ["__proto__", "constructor", "prototype"];

/// Checks a surface's components: a JSON array of objects, each with a string `id` (unique)
/// and a string `component`, one with id `"root"`. The first failure is the reason.
pub fn validate_components(components: &Value) -> Result<(), String> {
    let Value::Array(components) = components else {
        return Err("components is not a JSON array".into());
    };
    let mut ids = HashSet::new();
    for (i, c) in components.iter().enumerate() {
        let Some(o) = c.as_object() else {
            return Err(format!("component {i} is not an object"));
        };
        let Some(id) = o.get("id").and_then(Value::as_str) else {
            return Err(format!("component {i} has no string id"));
        };
        if !o.get("component").is_some_and(Value::is_string) {
            return Err(format!("component {id:?} has no string component"));
        }
        if !ids.insert(id) {
            return Err(format!("duplicate component id {id:?}"));
        }
    }
    if !ids.contains("root") {
        return Err("no component has id \"root\"".into());
    }
    Ok(())
}

/// Sets `value` at JSON Pointer `pointer` in `data`, as A2UI `updateDataModel` does: `"/"`
/// replaces the whole data model (`value` must then be an object); any other pointer starts
/// with `/`, its segments unescaped (`~1` is `/`, `~0` is `~`); missing parents are created as
/// objects, and a `null` value removes an object's key. A segment through a primitive, an
/// array index that is not a number at most the array's length (which appends), an empty
/// segment and the segments the renderer forbids are refused. On error, `data` is unchanged.
pub fn apply_pointer(data: &mut Value, pointer: &str, value: Value) -> Result<(), String> {
    if pointer == "/" {
        if !value.is_object() {
            return Err("path \"/\" replaces the data model, which must be an object".into());
        }
        *data = value;
        return Ok(());
    }
    let segments = pointer_segments(pointer)?;
    let depth = segments.len() + depth(&value);
    if depth > MAX_UPDATE_DEPTH {
        return Err(format!(
            "path and value nest {depth} levels deep; at most {MAX_UPDATE_DEPTH}"
        ));
    }
    // Checked on a dry run first, so a refused update leaves `data` as it was.
    let (last, parents) = segments
        .split_last()
        .expect("split yields one segment at least");
    walk(&mut data.clone(), parents, last, Value::Null, pointer)?;
    walk(data, parents, last, value, pointer)
}

/// Removes what JSON Pointer `pointer` names in `data`, as A2UI v1.0 `updateDataModel` does
/// for a message without `value` (web_core `DataModel.set(path, undefined)`): `"/"` empties
/// the data model; an object's key is removed; a list item becomes `null`, so the list keeps
/// its length; a path that names nothing (a missing key or parent, an index past the end, a
/// segment through a primitive) changes nothing. The pointer is checked as
/// [`apply_pointer`] checks it, and a refused one leaves `data` as it was.
pub fn remove_pointer(data: &mut Value, pointer: &str) -> Result<(), String> {
    if pointer == "/" {
        *data = Value::Object(Map::new());
        return Ok(());
    }
    let segments = pointer_segments(pointer)?;
    let (last, parents) = segments
        .split_last()
        .expect("split yields one segment at least");
    let mut cur = data;
    for seg in parents {
        let next = match cur {
            Value::Object(m) => m.get_mut(seg),
            Value::Array(a) => list_index(seg).and_then(|i| a.get_mut(i)),
            _ => None,
        };
        match next {
            Some(v) => cur = v,
            None => return Ok(()),
        }
    }
    match cur {
        Value::Object(m) => {
            m.remove(last);
        }
        Value::Array(a) => {
            if let Some(v) = list_index(last).and_then(|i| a.get_mut(i)) {
                *v = Value::Null;
            }
        }
        _ => {}
    }
    Ok(())
}

/// A list index segment (decimal digits, no leading zero), or `None`.
fn list_index(seg: &str) -> Option<usize> {
    let digits = !seg.is_empty()
        && seg.bytes().all(|b| b.is_ascii_digit())
        && (seg == "0" || !seg.starts_with('0'));
    digits.then(|| seg.parse().ok()).flatten()
}

/// The unescaped segments of data-update pointer `pointer` (not `"/"`): at most
/// [`MAX_POINTER_BYTES`] and [`MAX_POINTER_SEGMENTS`], starting with `/`, no empty or
/// forbidden segment.
fn pointer_segments(pointer: &str) -> Result<Vec<String>, String> {
    if pointer.len() > MAX_POINTER_BYTES {
        return Err(format!(
            "path of {} bytes; at most {MAX_POINTER_BYTES}",
            pointer.len()
        ));
    }
    let Some(rest) = pointer.strip_prefix('/') else {
        return Err(format!(
            "path {:?} is not a JSON Pointer (it must start with \"/\")",
            cut(pointer)
        ));
    };
    let count = rest.split('/').count();
    if count > MAX_POINTER_SEGMENTS {
        return Err(format!(
            "path of {count} segments; at most {MAX_POINTER_SEGMENTS}"
        ));
    }
    let segments = rest
        .split('/')
        .map(|s| {
            unescape(s).ok_or_else(|| format!("path {:?} has a bad segment {s:?}", cut(pointer)))
        })
        .collect::<Result<Vec<_>, _>>()?;
    if let Some(s) = segments
        .iter()
        .find(|s| FORBIDDEN_SEGMENTS.contains(&s.as_str()))
    {
        return Err(format!("path segment {s:?} is not allowed"));
    }
    Ok(segments)
}

fn walk(
    data: &mut Value,
    parents: &[String],
    last: &str,
    value: Value,
    pointer: &str,
) -> Result<(), String> {
    let through = |s: &str| format!("path {:?}: {s:?} is not an object or array", cut(pointer));
    let mut cur = data;
    for seg in parents {
        cur = match cur {
            Value::Object(m) => {
                let next = m
                    .entry(seg.clone())
                    .or_insert_with(|| Value::Object(Map::new()));
                if next.is_null() {
                    *next = Value::Object(Map::new());
                }
                next
            }
            Value::Array(a) => {
                let i = index(seg, a.len(), pointer)?;
                if i == a.len() {
                    a.push(Value::Object(Map::new()));
                }
                let next = &mut a[i];
                if next.is_null() {
                    *next = Value::Object(Map::new());
                }
                next
            }
            _ => return Err(through(seg)),
        };
        if !(cur.is_object() || cur.is_array()) {
            return Err(through(seg));
        }
    }
    match cur {
        Value::Object(m) => {
            if value.is_null() {
                m.remove(last);
            } else {
                m.insert(last.to_owned(), value);
            }
        }
        Value::Array(a) => {
            let i = index(last, a.len(), pointer)?;
            if i == a.len() {
                a.push(value);
            } else {
                a[i] = value;
            }
        }
        _ => return Err(through(last)),
    }
    Ok(())
}

/// How many levels of arrays and objects `v` nests (0 for a scalar). `v` came from serde_json,
/// so it is at most 128 levels deep and the recursion is bounded.
fn depth(v: &Value) -> usize {
    match v {
        Value::Array(a) => 1 + a.iter().map(depth).max().unwrap_or(0),
        Value::Object(m) => 1 + m.values().map(depth).max().unwrap_or(0),
        _ => 0,
    }
}

/// An array index segment: decimal digits, no leading zero, at most `len` (which appends).
fn index(seg: &str, len: usize, pointer: &str) -> Result<usize, String> {
    let digits = !seg.is_empty()
        && seg.bytes().all(|b| b.is_ascii_digit())
        && (seg == "0" || !seg.starts_with('0'));
    match seg.parse::<usize>() {
        Ok(i) if digits && i <= len => Ok(i),
        _ => Err(format!(
            "path {:?}: {seg:?} is not an index into an array of {len}",
            cut(pointer)
        )),
    }
}

/// A JSON Pointer segment unescaped; `None` when empty or for a `~` not followed by `0` or `1`.
fn unescape(seg: &str) -> Option<String> {
    if seg.is_empty() {
        return None;
    }
    let mut out = String::with_capacity(seg.len());
    let mut chars = seg.chars();
    while let Some(c) = chars.next() {
        if c == '~' {
            match chars.next() {
                Some('0') => out.push('~'),
                Some('1') => out.push('/'),
                _ => return None,
            }
        } else {
            out.push(c);
        }
    }
    Some(out)
}

/// `s` cut to [`MAX_REASON_CHARS`] characters.
fn cut(s: &str) -> String {
    match s.char_indices().nth(MAX_REASON_CHARS) {
        Some((i, _)) => format!("{}…", &s[..i]),
        None => s.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn remove_pointer_removes_what_it_names() {
        let mut d = json!({"a": {"b": 1, "c": 2}, "l": [1, {"k": 2}, 3]});
        remove_pointer(&mut d, "/a/b").unwrap();
        remove_pointer(&mut d, "/l/1/k").unwrap();
        // A list item becomes null: the list keeps its length (web_core `DataModel.set`).
        remove_pointer(&mut d, "/l/0").unwrap();
        assert_eq!(d, json!({"a": {"c": 2}, "l": [null, {}, 3]}));
        // Nothing there: no change, no parents made.
        let before = d.clone();
        for nothing in ["/x/y", "/l/9", "/l/x", "/l/01", "/a/c/d", "/a/zz"] {
            remove_pointer(&mut d, nothing).unwrap();
            assert_eq!(d, before, "{nothing}");
        }
        for bad in ["/__proto__/x", "a", "", "/a//b", "/a~2"] {
            assert!(remove_pointer(&mut d, bad).is_err(), "{bad}");
            assert_eq!(d, before, "{bad}");
        }
        remove_pointer(&mut d, "/").unwrap();
        assert_eq!(d, json!({}));
    }

    #[test]
    fn apply_pointer_creates_parents() {
        let mut d = json!({"a": 1});
        apply_pointer(&mut d, "/b/c/d", json!(2)).unwrap();
        assert_eq!(d, json!({"a": 1, "b": {"c": {"d": 2}}}));
        apply_pointer(&mut d, "/a", json!("x")).unwrap();
        assert_eq!(d["a"], "x");
        apply_pointer(&mut d, "/b", Value::Null).unwrap();
        assert_eq!(d, json!({"a": "x"}));
        let mut d = json!({"l": [1, 2]});
        apply_pointer(&mut d, "/l/1", json!(5)).unwrap();
        apply_pointer(&mut d, "/l/2", json!(6)).unwrap();
        apply_pointer(&mut d, "/l/3/k", json!(7)).unwrap();
        assert_eq!(d, json!({"l": [1, 5, 6, {"k": 7}]}));
        for bad in [
            "/a/b",
            "/l/9",
            "/l/x",
            "/l/01",
            "/__proto__/x",
            "a",
            "",
            "/a//b",
            "/a~2",
        ] {
            let mut d2 = json!({"a": 1, "l": []});
            let before = d2.clone();
            assert!(apply_pointer(&mut d2, bad, json!(1)).is_err(), "{bad}");
            assert_eq!(d2, before, "{bad}");
        }
    }

    #[test]
    fn apply_pointer_bounds() {
        let mut d = json!({});
        let t = std::time::Instant::now();
        let huge = "/a".repeat(512 * 1024);
        let e = apply_pointer(&mut d, &huge, json!(1)).unwrap_err();
        assert!(e.contains("bytes"), "{e}");
        assert!(t.elapsed() < std::time::Duration::from_secs(1));
        let deep = "/a".repeat(MAX_POINTER_SEGMENTS + 1);
        let e = apply_pointer(&mut d, &deep, json!(1)).unwrap_err();
        assert!(e.contains("segments"), "{e}");
        apply_pointer(&mut d, &"/a".repeat(MAX_POINTER_SEGMENTS), json!(1)).unwrap();
        let mut value = json!(1);
        for _ in 0..40 {
            value = json!([value]);
        }
        let mut d = json!({});
        let e = apply_pointer(&mut d, &"/a".repeat(30), value).unwrap_err();
        assert!(e.contains("levels deep"), "{e}");
        assert_eq!(d, json!({}));
    }

    #[test]
    fn apply_pointer_root_replaces() {
        let mut d = json!({"a": 1});
        apply_pointer(&mut d, "/", json!({"b": 2})).unwrap();
        assert_eq!(d, json!({"b": 2}));
        for v in [json!([1]), json!(3), Value::Null, json!("s")] {
            let e = apply_pointer(&mut d, "/", v).unwrap_err();
            assert!(e.contains("must be an object"), "{e}");
        }
        assert_eq!(d, json!({"b": 2}));
    }

    #[test]
    fn apply_pointer_escapes() {
        let mut d = json!({});
        apply_pointer(&mut d, "/a~1b", json!(1)).unwrap();
        apply_pointer(&mut d, "/a~0b", json!(2)).unwrap();
        assert_eq!(d, json!({"a/b": 1, "a~b": 2}));
    }

    /// The UI's surface fixtures pass the shape checks.
    #[test]
    fn ui_fixtures_pass_shape_checks() {
        let ui = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../ui");
        // (The emulator test's `hello_surface.json` was a copy of `hello.json`; it went with
        // `home_shows_pinned_surface`, journey audit 2026-12-07.)
        let paths: Vec<_> = std::fs::read_dir(ui.join("test/fixtures/surfaces"))
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        assert!(paths.len() > 2);
        for p in paths {
            let v: Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
            validate_components(&v["components"]).unwrap_or_else(|e| panic!("{p:?}: {e}"));
        }
    }

    #[test]
    fn components_shape_checked() {
        let ok = json!([
            {"id": "root", "component": "Column", "children": ["t"]},
            {"id": "t", "component": "Text", "text": "hi"},
        ]);
        validate_components(&ok).unwrap();
        for (bad, why) in [
            (json!({}), "not a JSON array"),
            (json!([1]), "not an object"),
            (json!([{"component": "Text"}]), "no string id"),
            (json!([{"id": "root"}]), "no string component"),
            (
                json!([{"id": "root", "component": "Text"}, {"id": "root", "component": "Text"}]),
                "duplicate",
            ),
            (json!([{"id": "a", "component": "Text"}]), "\"root\""),
        ] {
            let e = validate_components(&bad).unwrap_err();
            assert!(e.contains(why), "{bad}: {e}");
        }
    }
}
