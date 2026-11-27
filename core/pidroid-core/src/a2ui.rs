//! The A2UI catalog in Rust (plan 1d Task 3): the one catalog the runtime uses
//! (`pidroidCatalog()`, written by `runtime-js/build.mjs`), the component checks behind every
//! pinned surface ([`validate_components`]), and A2UI `updateDataModel` semantics for data
//! refreshes ([`apply_pointer`]).
//!
//! Components are checked with `jsonschema` built without default features (F6): it has no HTTP
//! or file `$ref` resolution and no TLS. The catalog and the web_core common-types document its
//! `$ref`s name are registered up front; every other `$ref` reaches [`RefuseRetrieve`], which
//! fails the compile, so nothing is ever fetched.

use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

use jsonschema::{Registry, Retrieve, Uri, Validator};
use serde_json::{json, Map, Value};

/// `pidroidCatalog().transformedCatalog.toJson()`: the basic v1 catalog with PiDroid's
/// instructions.
pub const CATALOG_JSON: &str = include_str!("../../../runtime-js/dist/a2ui-catalog.json");
/// The web_core v1.0 common-types document, under the `$id` the catalog's `common_types.json`
/// refs resolve to.
pub const COMMON_TYPES_JSON: &str =
    include_str!("../../../runtime-js/dist/a2ui-common-types.json");

/// The draft the catalog is written in.
const DRAFT_2020_12: &str = "https://json-schema.org/draft/2020-12/schema";
/// Longest validation reason kept, in characters (a reason may quote the instance).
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

/// Refuses every retrieval: only the registered documents resolve.
struct RefuseRetrieve;

impl Retrieve for RefuseRetrieve {
    fn retrieve(
        &self,
        uri: &Uri<String>,
    ) -> Result<Value, Box<dyn std::error::Error + Send + Sync>> {
        Err(format!("external $ref {} refused: only the catalog's documents resolve", uri.as_str()).into())
    }
}

/// The catalog and common-types documents, registered under their `$id`s.
fn registry() -> Result<&'static Registry<'static>, String> {
    static REGISTRY: OnceLock<Result<Registry<'static>, String>> = OnceLock::new();
    REGISTRY
        .get_or_init(|| {
            let mut b = Registry::new()
                .retriever(RefuseRetrieve)
                .retrieve_known_draft_meta_schemas(false);
            for text in [CATALOG_JSON, COMMON_TYPES_JSON] {
                let doc: Value =
                    serde_json::from_str(text).map_err(|e| format!("catalog document: {e}"))?;
                let id = doc["$id"]
                    .as_str()
                    .ok_or("catalog document has no $id")?
                    .to_owned();
                b = b.add(id, doc).map_err(|e| e.to_string())?;
            }
            b.prepare().map_err(|e| e.to_string())
        })
        .as_ref()
        .map_err(Clone::clone)
}

/// Compiles `schema` against the registered documents only.
fn compile(schema: &Value) -> Result<Validator, String> {
    jsonschema::options()
        .with_registry(registry()?)
        .with_retriever(RefuseRetrieve)
        .build(schema)
        .map_err(|e| e.to_string())
}

/// One validator per catalog component, compiled at first use.
struct Catalog {
    components: HashMap<String, Validator>,
}

fn catalog() -> Result<&'static Catalog, String> {
    static CATALOG: OnceLock<Result<Catalog, String>> = OnceLock::new();
    CATALOG
        .get_or_init(|| {
            let doc: Value =
                serde_json::from_str(CATALOG_JSON).map_err(|e| format!("catalog: {e}"))?;
            let id = doc["$id"].as_str().ok_or("catalog has no $id")?;
            let names = doc["components"]
                .as_object()
                .ok_or("catalog has no components")?;
            let mut components = HashMap::new();
            for name in names.keys() {
                let pointer = escape(name);
                let schema = json!({"$schema": DRAFT_2020_12, "$ref": format!("{id}#/components/{pointer}")});
                let v = compile(&schema).map_err(|e| format!("catalog component {name}: {e}"))?;
                components.insert(name.clone(), v);
            }
            Ok(Catalog { components })
        })
        .as_ref()
        .map_err(Clone::clone)
}

/// The catalog's component names (for tests and diagnostics).
pub fn component_names() -> Result<Vec<String>, String> {
    let mut names: Vec<String> = catalog()?.components.keys().cloned().collect();
    names.sort();
    Ok(names)
}

/// Checks a surface's components: a JSON array of objects, each with a string `id` (unique)
/// and a string `component`, one with id `"root"` (the 1c shape checks), and each valid
/// against its component's schema in the catalog. A component the catalog lacks is refused.
/// The first failure is the reason.
pub fn validate_components(components: &Value) -> Result<(), String> {
    let Value::Array(components) = components else {
        return Err("components is not a JSON array".into());
    };
    let mut ids = HashSet::new();
    let mut named = Vec::with_capacity(components.len());
    for (i, c) in components.iter().enumerate() {
        let Some(o) = c.as_object() else {
            return Err(format!("component {i} is not an object"));
        };
        let Some(id) = o.get("id").and_then(Value::as_str) else {
            return Err(format!("component {i} has no string id"));
        };
        let Some(name) = o.get("component").and_then(Value::as_str) else {
            return Err(format!("component {id:?} has no string component"));
        };
        if !ids.insert(id) {
            return Err(format!("duplicate component id {id:?}"));
        }
        named.push((id, name, c));
    }
    if !ids.contains("root") {
        return Err("no component has id \"root\"".into());
    }
    let catalog = catalog()?;
    for (id, name, c) in named {
        let Some(v) = catalog.components.get(name) else {
            return Err(format!(
                "component {id:?}: {name:?} is not in the catalog"
            ));
        };
        if let Some(e) = v.iter_errors(c).next() {
            let at = e.instance_path().to_string();
            let at = if at.is_empty() { String::new() } else { format!(" at {at}") };
            return Err(format!("component {id:?} ({name}){at}: {}", cut(&e.to_string())));
        }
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
    let depth = count + depth(&value);
    if depth > MAX_UPDATE_DEPTH {
        return Err(format!(
            "path and value nest {depth} levels deep; at most {MAX_UPDATE_DEPTH}"
        ));
    }
    let segments = rest
        .split('/')
        .map(|s| unescape(s).ok_or_else(|| format!("path {:?} has a bad segment {s:?}", cut(pointer))))
        .collect::<Result<Vec<_>, _>>()?;
    if let Some(s) = segments.iter().find(|s| FORBIDDEN_SEGMENTS.contains(&s.as_str())) {
        return Err(format!("path segment {s:?} is not allowed"));
    }
    // Checked on a dry run first, so a refused update leaves `data` as it was.
    let (last, parents) = segments.split_last().expect("split yields one segment at least");
    walk(&mut data.clone(), parents, last, Value::Null, pointer)?;
    walk(data, parents, last, value, pointer)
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
                let next = m.entry(seg.clone()).or_insert_with(|| Value::Object(Map::new()));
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

/// `seg` escaped for a JSON Pointer.
fn escape(seg: &str) -> String {
    seg.replace('~', "~0").replace('/', "~1")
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
        for bad in ["/a/b", "/l/9", "/l/x", "/l/01", "/__proto__/x", "a", "", "/a//b", "/a~2"] {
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

    #[test]
    fn unknown_ref_fails_closed() {
        let schema = json!({
            "$schema": DRAFT_2020_12,
            "properties": {"x": {"$ref": "https://evil.example/x.json"}},
        });
        let Err(e) = compile(&schema) else {
            panic!("an unknown $ref must not compile")
        };
        assert!(e.contains("https://evil.example/x.json"), "{e}");
        assert!(e.contains("refused"), "{e}");
        // A file ref is refused the same way.
        let schema = json!({"$schema": DRAFT_2020_12, "$ref": "file:///etc/passwd"});
        assert!(compile(&schema).is_err());
    }

    /// The UI's surface fixtures are what the catalog accepts, except the one meant broken.
    #[test]
    fn ui_fixtures_pass_catalog() {
        let ui = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../ui");
        let mut paths: Vec<_> = std::fs::read_dir(ui.join("test/fixtures/surfaces"))
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        paths.push(ui.join("integration_test/fixtures/hello_surface.json"));
        assert!(paths.len() > 2);
        for p in paths {
            let v: Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
            let res = validate_components(&v["components"]);
            if p.ends_with("broken.json") {
                assert!(res.unwrap_err().contains("not in the catalog"));
            } else {
                res.unwrap_or_else(|e| panic!("{p:?}: {e}"));
            }
        }
    }

    #[test]
    fn catalog_compiles_every_component() {
        let doc: Value = serde_json::from_str(CATALOG_JSON).unwrap();
        assert_eq!(doc["$id"], crate::surfaces::BASIC_CATALOG_V1);
        let names = component_names().unwrap();
        assert!(names.len() >= 18, "{names:?}");
        for n in ["Text", "Column", "Row", "Button", "Modal", "DateTimeInput"] {
            assert!(names.iter().any(|x| x == n), "{n}");
        }
    }

    #[test]
    fn components_checked_against_schemas() {
        let ok = json!([
            {"id": "root", "component": "Column", "children": ["t", "b", "f"]},
            {"id": "t", "component": "Text", "text": {"@path": "/t"}},
            {"id": "b", "component": "Button", "child": "t", "action": {"event": {"name": "go"}}},
            {"id": "f", "component": "Text", "text": {"@call": "formatString", "args": {"value": "Hi ${/t}"}}},
        ]);
        validate_components(&ok).unwrap();
        let e = validate_components(&json!([{"id": "root", "component": "Text"}])).unwrap_err();
        assert!(e.contains("\"root\" (Text)") && e.contains("text"), "{e}");
        let e = validate_components(&json!([{"id": "root", "component": "Chart"}])).unwrap_err();
        assert!(e.contains("not in the catalog"), "{e}");
        let e = validate_components(&json!([
            {"id": "root", "component": "Text", "text": "x", "variant": "huge"}
        ]))
        .unwrap_err();
        assert!(e.contains("/variant"), "{e}");
        // A function the catalog lacks, through the common types' `catalog.json` ref.
        let e = validate_components(&json!([
            {"id": "root", "component": "Text", "text": {"@call": "fetchUrl", "args": {}}}
        ]))
        .unwrap_err();
        assert!(e.contains("/text"), "{e}");
    }
}
