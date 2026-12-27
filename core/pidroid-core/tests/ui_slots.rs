//! The UI slot store in `surfaces.db`: stacking and last-wins resolution, scope, limits and
//! pruning (spec §5.2).

use crate::common;

use common::{inline, install, test_config, within};
use pidroid_core::agent::Agent;
use pidroid_core::runtime::Message;
use pidroid_core::surfaces::{
    SurfaceError, SurfaceInput, SurfaceStore, BASIC_CATALOG_V1, SURFACES_DB,
};
use pidroid_core::ui_slots::{SlotEntry, SlotName, SlotSurfaceIn};
use rusqlite::Connection;
use serde_json::{json, Value};

fn store() -> (tempfile::TempDir, SurfaceStore) {
    let dir = tempfile::tempdir().unwrap();
    let s = SurfaceStore::open(dir.path()).unwrap();
    (dir, s)
}

fn text(t: &str) -> SlotSurfaceIn {
    SlotSurfaceIn {
        catalog_id: BASIC_CATALOG_V1.into(),
        components: json!([{"id": "root", "component": "Text", "text": t}]),
        data: json!({}),
    }
}

fn names(entries: &[SlotEntry]) -> Vec<String> {
    entries
        .iter()
        .map(|e| format!("{}/{}", e.ext, e.key))
        .collect()
}

fn load(order: &[&str]) -> Vec<String> {
    order.iter().map(|s| s.to_string()).collect()
}

/// 2.0.0's version is migrated (`surfaces::tests`); one older than any release is refused.
#[test]
fn older_surfaces_db_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    Connection::open(dir.path().join(SURFACES_DB))
        .unwrap()
        .pragma_update(None, "user_version", 1)
        .unwrap();
    match SurfaceStore::open(dir.path()) {
        Err(SurfaceError::Version(1)) => {}
        other => panic!("expected Version(1), got {:?}", other.map(|_| ())),
    }
}

#[test]
fn slot_names_parse_the_spec_names() {
    for (s, slot, stacking) in [
        ("status", SlotName::Status, true),
        ("statusLine", SlotName::StatusLine, false),
        ("aboveComposer", SlotName::AboveComposer, true),
        ("belowComposer", SlotName::BelowComposer, true),
    ] {
        assert_eq!(s.parse::<SlotName>().unwrap(), slot);
        assert_eq!(slot.stacking(), stacking);
    }
    assert!("footer".parse::<SlotName>().is_err());
    assert!("Status".parse::<SlotName>().is_err());
}

#[test]
fn stacking_order_is_ord_then_load_then_key() {
    let (_d, s) = store();
    let a = SlotName::AboveComposer;
    for (ext, key, ord) in [
        ("zed", "k", 0),
        ("alpha", "b", 0),
        ("alpha", "a", 0),
        ("late", "k", 0),
        ("beta", "k", 0),
        ("alpha", "z", -5),
        ("zed", "first", 9),
    ] {
        s.slot_set(a, ext, key, None, Some(text("x")), ord, 1)
            .unwrap();
    }
    // An entry in another slot is not returned among these.
    s.slot_set(
        SlotName::BelowComposer,
        "alpha",
        "k",
        None,
        Some(text("x")),
        0,
        1,
    )
    .unwrap();
    let got = s.slots_for("c1", &load(&["zed", "alpha"])).unwrap();
    let above: Vec<_> = got.iter().filter(|e| e.slot == a).cloned().collect();
    // ord -5, then ord 0 by load order (zed, alpha), those not loaded after by name, then ord 9.
    assert_eq!(
        names(&above),
        [
            "alpha/z",
            "zed/k",
            "alpha/a",
            "alpha/b",
            "beta/k",
            "late/k",
            "zed/first"
        ]
    );
    assert_eq!(got.len(), above.len() + 1);
}

#[test]
fn status_line_last_wins_and_falls_back_on_clear() {
    let (_d, s) = store();
    let sl = SlotName::StatusLine;
    s.slot_set(sl, "one", "line", None, Some(text("1")), 0, 10)
        .unwrap();
    s.slot_set(sl, "two", "line", None, Some(text("2")), 0, 20)
        .unwrap();
    let got = s.slots_for("c1", &[]).unwrap();
    assert_eq!(names(&got), ["two/line"]);
    s.slot_set(sl, "two", "line", None, None, 0, 30).unwrap();
    let got = s.slots_for("c1", &[]).unwrap();
    assert_eq!(names(&got), ["one/line"]);
    // Setting again moves the extension to the front.
    s.slot_set(sl, "one", "line", None, Some(text("1b")), 0, 40)
        .unwrap();
    s.slot_set(sl, "two", "line", None, Some(text("2b")), 0, 35)
        .unwrap();
    assert_eq!(names(&s.slots_for("c1", &[]).unwrap()), ["one/line"]);
    s.slot_set(sl, "one", "line", None, None, 0, 50).unwrap();
    s.slot_set(sl, "two", "line", None, None, 0, 50).unwrap();
    assert!(s.slots_for("c1", &[]).unwrap().is_empty());
}

#[test]
fn conversation_row_overrides_global() {
    let (_d, s) = store();
    let st = SlotName::Status;
    s.slot_set(st, "e", "k", None, Some(text("global")), 0, 1)
        .unwrap();
    s.slot_set(st, "e", "other", None, Some(text("other")), 0, 1)
        .unwrap();
    s.slot_set(st, "e", "k", Some("c1"), Some(text("local")), 0, 2)
        .unwrap();
    let c1 = s.slots_for("c1", &[]).unwrap();
    assert_eq!(names(&c1), ["e/k", "e/other"]);
    assert_eq!(c1[0].conversation_id.as_deref(), Some("c1"));
    assert_eq!(c1[0].components[0]["text"], "local");
    assert_eq!(c1[1].conversation_id, None);
    let c2 = s.slots_for("c2", &[]).unwrap();
    assert_eq!(c2[0].conversation_id, None);
    assert_eq!(c2[0].components[0]["text"], "global");
    // Clearing the conversation row reveals the global one again.
    s.slot_set(st, "e", "k", Some("c1"), None, 0, 3).unwrap();
    assert_eq!(
        s.slots_for("c1", &[]).unwrap()[0].components[0]["text"],
        "global"
    );
}

#[test]
fn ninth_key_is_refused() {
    let (_d, s) = store();
    let st = SlotName::Status;
    for i in 0..8 {
        s.slot_set(st, "e", &format!("k{i}"), None, Some(text("x")), 0, 1)
            .unwrap();
    }
    let err = s
        .slot_set(st, "e", "k8", None, Some(text("x")), 0, 1)
        .unwrap_err();
    assert!(err.to_string().starts_with("LimitExceeded"), "{err}");
    // An existing key can still change, another extension and another slot have their own 8.
    s.slot_set(st, "e", "k3", None, Some(text("y")), 0, 2)
        .unwrap();
    s.slot_set(st, "other", "k8", None, Some(text("x")), 0, 1)
        .unwrap();
    s.slot_set(
        SlotName::AboveComposer,
        "e",
        "k8",
        None,
        Some(text("x")),
        0,
        1,
    )
    .unwrap();
    // Clearing one frees a place.
    s.slot_set(st, "e", "k0", None, None, 0, 3).unwrap();
    s.slot_set(st, "e", "k8", None, Some(text("x")), 0, 3)
        .unwrap();
}

#[test]
fn entry_over_32k_is_refused() {
    let (_d, s) = store();
    let mut big = text("x");
    big.data = json!({"pad": "x".repeat(32 * 1024)});
    let err = s
        .slot_set(SlotName::Status, "e", "k", None, Some(big), 0, 1)
        .unwrap_err();
    assert!(err.to_string().starts_with("LimitExceeded"), "{err}");
    assert!(s.slots_for("c1", &[]).unwrap().is_empty());
    // An update that grows an entry past the cap is refused too, leaving it unchanged.
    s.slot_set(SlotName::Status, "e", "k", None, Some(text("x")), 0, 1)
        .unwrap();
    let err = s
        .slot_update(
            SlotName::Status,
            "e",
            "k",
            None,
            "/pad",
            json!("x".repeat(33 * 1024)),
        )
        .unwrap_err();
    assert!(err.to_string().starts_with("LimitExceeded"), "{err}");
    assert_eq!(s.slots_for("c1", &[]).unwrap()[0].data, json!({}));
}

#[test]
fn invalid_entries_are_refused() {
    let (_d, s) = store();
    let set =
        |entry: SlotSurfaceIn| s.slot_set(SlotName::Status, "e", "k", None, Some(entry), 0, 1);
    let mut e = text("x");
    e.catalog_id = "https://example.com/catalog.json".into();
    assert!(matches!(set(e), Err(SurfaceError::Invalid(_))));
    let mut e = text("x");
    e.components = json!([{"id": "root"}]);
    assert!(matches!(set(e), Err(SurfaceError::Invalid(_))));
    let mut e = text("x");
    e.data = json!([1]);
    assert!(matches!(set(e), Err(SurfaceError::Invalid(_))));
    let mut e = text("x");
    e.data = json!({"app": {}});
    assert!(matches!(set(e), Err(SurfaceError::Invalid(_))));
    let mut e = text("x");
    e.catalog_id = "pidroid-app".into();
    set(e).unwrap();
    assert!(matches!(
        s.slot_set(
            SlotName::Status,
            "e",
            "bad key",
            None,
            Some(text("x")),
            0,
            1
        ),
        Err(SurfaceError::Invalid(_))
    ));
    assert!(matches!(
        s.slot_set(
            SlotName::Status,
            "e",
            "k",
            Some("bad id"),
            Some(text("x")),
            0,
            1
        ),
        Err(SurfaceError::Invalid(_))
    ));
}

#[test]
fn update_sets_data_at_a_pointer() {
    let (_d, s) = store();
    let st = SlotName::Status;
    let mut e = text("x");
    e.data = json!({"n": 1});
    s.slot_set(st, "e", "k", None, Some(e), 0, 1).unwrap();
    s.slot_update(st, "e", "k", None, "/a/b", json!(5)).unwrap();
    s.slot_update(st, "e", "k", None, "/n", Value::Null)
        .unwrap();
    let got = s.slots_for("c1", &[]).unwrap();
    assert_eq!(got[0].data, json!({"a": {"b": 5}}));
    let before = s.changes().borrow().to_owned();
    // The conversation-scoped row is a different row.
    assert!(matches!(
        s.slot_update(st, "e", "k", Some("c1"), "/a", json!(1)),
        Err(SurfaceError::NotFound(_))
    ));
    assert!(matches!(
        s.slot_update(st, "e", "nope", None, "/a", json!(1)),
        Err(SurfaceError::NotFound(_))
    ));
    assert_eq!(*s.changes().borrow(), before);
}

#[test]
fn update_under_app_is_refused() {
    let (_d, s) = store();
    let st = SlotName::Status;
    s.slot_set(st, "e", "k", None, Some(text("x")), 0, 1)
        .unwrap();
    for p in ["/app", "/app/conversation/model", "/app/"] {
        let err = s
            .slot_update(st, "e", "k", None, p, json!("x"))
            .unwrap_err();
        assert!(
            matches!(&err, SurfaceError::Invalid(m) if m.contains("/app is the app's")),
            "{p}: {err}"
        );
    }
    // The whole-model replace may not smuggle an `app` branch in.
    assert!(matches!(
        s.slot_update(st, "e", "k", None, "/", json!({"app": {}})),
        Err(SurfaceError::Invalid(_))
    ));
    // `/application` is not under `/app`.
    s.slot_update(st, "e", "k", None, "/application", json!(1))
        .unwrap();
}

#[test]
fn remove_ext_and_keep_only_prune() {
    let (_d, s) = store();
    for ext in ["a", "b", "c"] {
        s.slot_set(SlotName::Status, ext, "k", None, Some(text("x")), 0, 1)
            .unwrap();
        s.slot_set(
            SlotName::AboveComposer,
            ext,
            "k",
            Some("c1"),
            Some(text("x")),
            0,
            1,
        )
        .unwrap();
    }
    s.slots_remove_ext("a").unwrap();
    let got = s.slots_for("c1", &[]).unwrap();
    assert_eq!(got.len(), 4);
    assert!(got.iter().all(|e| e.ext != "a"));
    let keep: std::collections::BTreeSet<String> = ["c".to_string()].into();
    s.slots_keep_only(&keep).unwrap();
    let got = s.slots_for("c1", &[]).unwrap();
    assert_eq!(names(&got), ["c/k", "c/k"]);
    s.slots_keep_only(&Default::default()).unwrap();
    assert!(s.slots_for("c1", &[]).unwrap().is_empty());
}

#[test]
fn changes_tick_on_slot_writes_only_when_something_changed() {
    let (_d, s) = store();
    let rx = s.changes();
    let n = |rx: &tokio::sync::watch::Receiver<u64>| *rx.borrow();
    let start = n(&rx);
    s.slot_set(SlotName::Status, "e", "k", None, Some(text("x")), 0, 1)
        .unwrap();
    assert_eq!(n(&rx), start + 1);
    s.slots_remove_ext("nobody").unwrap();
    s.slot_set(SlotName::Status, "e", "gone", None, None, 0, 1)
        .unwrap();
    assert_eq!(n(&rx), start + 1);
    s.slots_remove_ext("e").unwrap();
    assert_eq!(n(&rx), start + 2);
}

#[test]
fn archive_check_accepts_v3() {
    // A fresh store is v3 and carries `ui_slots`, which `check_archived` (unit-tested in
    // `surfaces.rs`) compares against the schema.
    let (dir, s) = store();
    s.slot_set(SlotName::Status, "e", "k", None, Some(text("x")), 0, 1)
        .unwrap();
    drop(s);
    let c = Connection::open(dir.path().join(SURFACES_DB)).unwrap();
    let v: i64 = c
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .unwrap();
    assert_eq!(v, 3);
    let table: i64 = c
        .query_row(
            "SELECT COUNT(*) FROM sqlite_schema WHERE name = 'ui_slots'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(table, 1);
}

// The `ui_slot_set` and `ui_slot_update` host functions, as `pidroid:ui` calls them.

/// Extension `name` defining one tool, `greet`.
fn greeter(name: &str) -> pidroid_core::ext::Snapshot {
    inline(
        name,
        &format!(
            r#"import {{ defineExtension, defineTool }} from "@earendil-works/pi-durable";
import {{ obj }} from "@earendil-works/pi-schema";
export const E = defineExtension({{ name: "{name}", tools: [defineTool({{ name: "greet", description: "x", parameters: obj({{}}), execute: async () => ({{ output: [] }}) }})] }});
"#
        ),
    )
}

async fn start(dir: &std::path::Path) -> (Agent, test_support::ScriptedServer) {
    let server = test_support::ScriptedServer::start(vec![]).await;
    let agent = within("start", Agent::start(test_config(dir, &server.origin())))
        .await
        .unwrap();
    (agent, server)
}

async fn host(agent: &Agent, name: &str, args: Value) -> Result<Value, String> {
    let out = agent
        .debug_host_call(name, Message::json(args.to_string()))
        .await?;
    Ok(serde_json::from_str(&out.json).unwrap())
}

fn slot_args(ext: &str, text: &str) -> Value {
    json!({
        "ext": ext, "slot": "status", "key": "k",
        "surface": {"components": [{"id": "root", "component": "Text", "text": text}]},
    })
}

/// The slot entries other than the `status-line` built-in's model segment, which every boot sets.
fn held(agent: &Agent) -> Vec<SlotEntry> {
    let mut entries = agent
        .debug_surfaces()
        .slots_for("1", &["greeter".to_string()])
        .unwrap();
    entries.retain(|e| e.ext != "status-line");
    entries
}

#[tokio::test(flavor = "multi_thread")]
async fn slot_set_host_fn_stores_entry() {
    let dir = tempfile::tempdir().unwrap();
    install(dir.path(), &[greeter("greeter")]);
    let (agent, _server) = start(dir.path()).await;
    host(&agent, "ui_slot_set", slot_args("greeter", "hi"))
        .await
        .unwrap();
    let entries = held(&agent);
    assert_eq!(names(&entries), ["greeter/k"]);
    // The catalog defaults to the app's superset catalog; the data to an empty model.
    assert_eq!(entries[0].catalog_id, "pidroid-app");
    assert_eq!(entries[0].data, json!({}));
    host(
        &agent,
        "ui_slot_set",
        json!({"ext": "greeter", "slot": "status", "key": "k", "surface": {
            "components": [{"id": "root", "component": "Text", "text": {"path": "/n"}}],
            "data": {"n": 1}, "catalogId": BASIC_CATALOG_V1}}),
    )
    .await
    .unwrap();
    host(
        &agent,
        "ui_slot_update",
        json!({"ext": "greeter", "slot": "status", "key": "k", "path": "/n", "value": 2}),
    )
    .await
    .unwrap();
    let entries = held(&agent);
    assert_eq!(entries[0].catalog_id, BASIC_CATALOG_V1);
    assert_eq!(entries[0].data, json!({"n": 2}));
    // No surface clears the entry; a bad slot or catalog is `invalid`.
    host(
        &agent,
        "ui_slot_set",
        json!({"ext": "greeter", "slot": "status", "key": "k"}),
    )
    .await
    .unwrap();
    assert!(held(&agent).is_empty());
    let err = host(
        &agent,
        "ui_slot_set",
        json!({"ext": "greeter", "slot": "footer", "key": "k"}),
    )
    .await
    .unwrap_err();
    assert!(err.starts_with("invalid:"), "{err}");
    let mut bad = slot_args("greeter", "x");
    bad["surface"]["catalogId"] = json!("https://example.com/catalog.json");
    let err = host(&agent, "ui_slot_set", bad).await.unwrap_err();
    assert!(err.starts_with("invalid:"), "{err}");
    let err = host(&agent, "ui_slot_set", slot_args("ghost", "x"))
        .await
        .unwrap_err();
    assert!(err.starts_with("BadHandle: unknown extension"), "{err}");
    within("close", agent.close()).await.unwrap();
}

/// `ui_slots_declare` sets and removes an extension's global surfaces together: one bad surface
/// stores none of them and removes nothing.
#[tokio::test(flavor = "multi_thread")]
async fn declare_is_all_or_nothing() {
    let dir = tempfile::tempdir().unwrap();
    install(dir.path(), &[greeter("greeter")]);
    let (agent, _server) = start(dir.path()).await;
    let declared = |key: &str, text: &str| {
        let mut args = slot_args("greeter", text);
        json!({"slot": "status", "key": key, "surface": args["surface"].take()})
    };
    host(
        &agent,
        "ui_slots_declare",
        json!({"ext": "greeter", "slots": [declared("old", "a")], "remove": []}),
    )
    .await
    .unwrap();
    assert_eq!(names(&held(&agent)), ["greeter/old"]);
    let mut bad = declared("bad", "x");
    bad["surface"]["catalogId"] = json!("https://example.com/catalog.json");
    let err = host(
        &agent,
        "ui_slots_declare",
        json!({"ext": "greeter", "slots": [declared("good", "b"), bad],
               "remove": [{"slot": "status", "key": "old"}]}),
    )
    .await
    .unwrap_err();
    assert!(err.starts_with("invalid:"), "{err}");
    assert_eq!(names(&held(&agent)), ["greeter/old"]);
    host(
        &agent,
        "ui_slots_declare",
        json!({"ext": "greeter", "slots": [declared("good", "b")],
               "remove": [{"slot": "status", "key": "old"}]}),
    )
    .await
    .unwrap();
    let entries = held(&agent);
    assert_eq!(names(&entries), ["greeter/good"]);
    assert_eq!(entries[0].conversation_id, None);
    let err = host(
        &agent,
        "ui_slots_declare",
        json!({"ext": "ghost", "slots": [declared("good", "b")], "remove": []}),
    )
    .await
    .unwrap_err();
    assert!(err.starts_with("BadHandle: unknown extension"), "{err}");
    within("close", agent.close()).await.unwrap();
}

/// `updateSlot` on an entry the extension does not hold rejects with `NotFound`, not a database error.
#[tokio::test(flavor = "multi_thread")]
async fn slot_update_of_a_missing_entry_is_not_found() {
    let dir = tempfile::tempdir().unwrap();
    install(dir.path(), &[greeter("greeter")]);
    let (agent, _server) = start(dir.path()).await;
    let err = host(
        &agent,
        "ui_slot_update",
        json!({"ext": "greeter", "slot": "status", "key": "gone", "path": "/n", "value": 2}),
    )
    .await
    .unwrap_err();
    assert!(err.starts_with("NotFound: no surface "), "{err}");
    within("close", agent.close()).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn slot_set_claiming_other_ext_in_a_call_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    install(dir.path(), &[greeter("greeter")]);
    let (agent, _server) = start(dir.path()).await;
    let v = host(
        &agent,
        "broker_check",
        json!({"taskId": "t1", "tool": "greet", "requests": []}),
    )
    .await
    .unwrap();
    let lease = v["lease"].as_str().unwrap().to_string();
    let mut args = slot_args("a2ui", "x");
    args["call"] = json!(lease);
    assert_eq!(
        host(&agent, "ui_slot_set", args).await,
        Err("CapabilityDenied: call belongs to greeter".into())
    );
    assert!(held(&agent).is_empty());
    // With no claim, the lease's extension holds the entry.
    let mut args = slot_args("greeter", "x");
    args["call"] = json!(lease);
    args.as_object_mut().unwrap().remove("ext");
    host(&agent, "ui_slot_set", args).await.unwrap();
    assert_eq!(names(&held(&agent)), ["greeter/k"]);
    within("close", agent.close()).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn deactivate_clears_slots() {
    let dir = tempfile::tempdir().unwrap();
    install(dir.path(), &[greeter("greeter")]);
    let (agent, _server) = start(dir.path()).await;
    host(&agent, "ui_slot_set", slot_args("greeter", "hi"))
        .await
        .unwrap();
    host(&agent, "ui_slot_set", slot_args("a2ui", "built-in"))
        .await
        .unwrap();
    assert_eq!(held(&agent).len(), 2);
    within("deactivate", agent.deactivate("greeter"))
        .await
        .unwrap();
    assert_eq!(names(&held(&agent)), ["a2ui/k"]);
    within("close", agent.close()).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn boot_drops_slots_of_unloaded_extensions() {
    let dir = tempfile::tempdir().unwrap();
    install(dir.path(), &[greeter("greeter")]);
    let (agent, _server) = start(dir.path()).await;
    host(&agent, "ui_slot_set", slot_args("greeter", "hi"))
        .await
        .unwrap();
    host(&agent, "ui_slot_set", slot_args("a2ui", "built-in"))
        .await
        .unwrap();
    // An entry whose extension is not installed (left by an earlier boot).
    agent
        .debug_surfaces()
        .slot_set(SlotName::Status, "ghost", "k", None, Some(text("x")), 0, 1)
        .unwrap();
    within("close", agent.close()).await.unwrap();
    let (agent, _server) = start(dir.path()).await;
    let order: Vec<String> = vec![];
    let kept: Vec<String> = names(&agent.debug_surfaces().slots_for("1", &order).unwrap());
    // The `status-line` built-in sets its segment at every boot.
    assert_eq!(kept, ["a2ui/k", "greeter/k", "status-line/model"]);
    within("close", agent.close()).await.unwrap();
}

/// Extension `name` that sets a global `status` segment `seg` at the top level of its module,
/// and then, with `fail`, throws.
fn segment_setter(name: &str, fail: bool) -> pidroid_core::ext::Snapshot {
    let tail = if fail {
        r#"throw new Error("boom at load");"#
    } else {
        ""
    };
    inline(
        name,
        &format!(
            r#"import {{ defineExtension }} from "@earendil-works/pi-durable";
import {{ setSlot }} from "pidroid:ui";
export const E = defineExtension({{ name: "{name}", tools: [] }});
await setSlot("status", "seg", {{ components: [{{ id: "root", component: "Text", text: "{name} at load" }}] }});
{tail}
"#
        ),
    )
}

/// An installed extension sets its surfaces while its module loads (spec §5.4: a third-party
/// segment beside the built-in one): the call is attributed to the extension loading. A load
/// that fails afterwards turns the version off, which removes what it set, and leaves its name
/// unknown, so nothing can set a surface in its name.
#[tokio::test(flavor = "multi_thread")]
async fn load_time_set_slot_of_installed_extension() {
    let dir = tempfile::tempdir().unwrap();
    install(
        dir.path(),
        &[
            segment_setter("battery", false),
            segment_setter("broken", true),
        ],
    );
    let (agent, _server) = start(dir.path()).await;
    let order: Vec<String> = vec![];
    let entries = agent.debug_surfaces().slots_for("1", &order).unwrap();
    let battery = entries
        .iter()
        .find(|e| e.ext == "battery")
        .expect("battery's segment");
    assert_eq!(battery.key, "seg");
    assert_eq!(battery.components[0]["text"], "battery at load");
    assert!(!entries.iter().any(|e| e.ext == "broken"), "{entries:?}");
    let versions = agent.extensions().versions().unwrap();
    let state = |name: &str| {
        let v = versions.iter().find(|v| v.name == name).unwrap();
        (v.active, v.load_error.is_some())
    };
    assert_eq!(state("battery"), (true, false));
    assert_eq!(state("broken"), (false, true));
    let err = host(&agent, "ui_slot_set", slot_args("broken", "x"))
        .await
        .unwrap_err();
    assert!(err.starts_with("BadHandle: unknown extension"), "{err}");
    // The built-in status segment is still there beside it.
    assert!(entries
        .iter()
        .any(|e| e.ext == "status-line" && e.key == "model"));
    within("close", agent.close()).await.unwrap();
}

#[test]
fn render_ui_with_pidroid_app_catalog_is_refused() {
    // Chat surfaces (`render_ui`, pins) are basic-catalog only; `pidroid-app` is for slots.
    let (_d, s) = store();
    let pin = |catalog: &str| SurfaceInput {
        catalog_id: catalog.into(),
        components_json: json!([{"id": "root", "component": "Text", "text": "x"}]).to_string(),
        data_json: "{}".into(),
        surface_key: "s".into(),
        conversation_id: Some("1".into()),
    };
    assert!(matches!(
        s.pin(&pin("pidroid-app"), 1),
        Err(SurfaceError::Invalid(_))
    ));
    s.pin(&pin(BASIC_CATALOG_V1), 1).unwrap();
    let create = json!({"version": "1.0", "createSurface": {
        "surfaceId": "s", "catalogId": "pidroid-app",
        "components": [{"id": "root", "component": "Text", "text": "x"}]}});
    assert!(matches!(
        s.apply_messages("1", &[create], 2),
        Err(SurfaceError::Invalid(_))
    ));
}

// App-level slot streaming ([`App::watch_ui_slots`]).

mod stream {
    use std::path::Path;
    use std::sync::Arc;
    use std::time::Duration;

    use super::{text, within};
    use crate::common::{config_without_key, keyed_row, TEST_KEY};
    use pidroid_core::app::{App, AppConfig, AppStatus};
    use pidroid_core::ui::api::types::UiSlots;
    use pidroid_core::ui_slots::SlotName;
    use pidroid_core::waker::RecordingPlatform;
    use tokio::sync::watch;

    const NO_SERVER: &str = "http://127.0.0.1:9";

    fn app(dir: &Path) -> Arc<App> {
        App::new(AppConfig::new(
            config_without_key(dir, NO_SERVER),
            RecordingPlatform::new(),
        ))
    }

    async fn running(dir: &Path) -> Arc<App> {
        let app = app(dir);
        let status = within(
            "set key",
            app.set_provider_key(&keyed_row().expect("a built-in ships").id, TEST_KEY),
        )
        .await
        .unwrap();
        assert_eq!(status, AppStatus::Running);
        app
    }

    fn watch_slots(app: &App, conversation: &str) -> watch::Receiver<Arc<UiSlots>> {
        let (tx, rx) = watch::channel(Arc::new(UiSlots::default()));
        app.watch_ui_slots(conversation, &tokio::runtime::Handle::current(), move |s| {
            tx.send(s).is_ok()
        })
        .unwrap();
        rx
    }

    /// Waits for a push satisfying `ok`.
    async fn until(rx: &mut watch::Receiver<Arc<UiSlots>>, ok: impl Fn(&UiSlots) -> bool) {
        within("slots push", async {
            loop {
                if ok(&rx.borrow_and_update()) {
                    return;
                }
                rx.changed().await.unwrap();
            }
        })
        .await
    }

    #[tokio::test]
    async fn watch_ui_slots_sees_set_and_clear() {
        let dir = tempfile::tempdir().unwrap();
        let app = running(dir.path()).await;
        let mut rx = watch_slots(&app, "1");
        until(&mut rx, |s| s.conversation_id == "1").await;
        // The `status-line` built-in's model segment is there from boot.
        until(&mut rx, |s| s.status.len() == 1).await;
        assert_eq!(rx.borrow().status[0].ext, "status-line");
        app.debug_slot_set(SlotName::Status, "demo", "k", None, Some(text("hi")))
            .await
            .unwrap();
        app.debug_slot_set(
            SlotName::StatusLine,
            "demo",
            "line",
            Some("1"),
            Some(text("ln")),
        )
        .await
        .unwrap();
        until(&mut rx, |s| s.status.len() == 2 && s.status_line.is_some()).await;
        {
            let s = rx.borrow();
            assert_eq!(s.conversation_id, "1");
            let demo = s.status.iter().find(|e| e.ext == "demo").unwrap();
            assert_eq!(demo.slot, "status");
            assert!(demo.components_json.contains("hi"));
        }
        app.debug_slot_set(SlotName::Status, "demo", "k", None, None)
            .await
            .unwrap();
        until(&mut rx, |s| s.status.len() == 1 && s.status_line.is_some()).await;
        // Another conversation does not see the scoped entry.
        let mut other = watch_slots(&app, "2");
        until(&mut other, |s| s.conversation_id == "2").await;
        assert!(other.borrow().status_line.is_none());
        within("shutdown", app.shutdown()).await.unwrap();
    }

    #[tokio::test]
    async fn slot_pushes_are_throttled_to_250ms() {
        let dir = tempfile::tempdir().unwrap();
        let app = running(dir.path()).await;
        let mut rx = watch_slots(&app, "1");
        let counter = tokio::spawn(async move {
            let mut pushes = 0;
            let mut last = None;
            while tokio::time::timeout(Duration::from_millis(900), rx.changed())
                .await
                .is_ok_and(|r| r.is_ok())
            {
                pushes += 1;
                last = Some(rx.borrow_and_update().clone());
            }
            (pushes, last)
        });
        for i in 0..100 {
            app.debug_slot_set(
                SlotName::AboveComposer,
                "demo",
                "k",
                None,
                Some(text(&format!("v{i}"))),
            )
            .await
            .unwrap();
        }
        let (pushes, last) = counter.await.unwrap();
        assert!((1..=5).contains(&pushes), "{pushes} pushes");
        let last = last.expect("a push");
        assert!(
            last.above_composer[0].components_json.contains("v99"),
            "the last push holds the last value: {last:?}"
        );
        within("shutdown", app.shutdown()).await.unwrap();
    }

    #[tokio::test]
    async fn slots_show_while_agent_is_closed() {
        let dir = tempfile::tempdir().unwrap();
        let first = running(dir.path()).await;
        first
            .debug_slot_set(
                SlotName::BelowComposer,
                "demo",
                "k",
                None,
                Some(text("kept")),
            )
            .await
            .unwrap();
        within("shutdown", first.shutdown()).await.unwrap();
        drop(first);

        let second = app(dir.path());
        assert_eq!(second.start(true).await, AppStatus::Paused);
        let mut rx = watch_slots(&second, "1");
        until(&mut rx, |s| s.below_composer.len() == 1).await;
        assert!(rx.borrow().below_composer[0]
            .components_json
            .contains("kept"));
        // A conversation id that is not one is refused.
        assert!(second
            .watch_ui_slots("nope", &tokio::runtime::Handle::current(), |_| true)
            .is_err());
        // Starting the agent keeps showing it.
        let status = within(
            "set key",
            second.set_provider_key(&keyed_row().unwrap().id, TEST_KEY),
        )
        .await
        .unwrap();
        assert_eq!(status, AppStatus::Running);
        second
            .debug_slot_set(SlotName::BelowComposer, "demo", "k", None, None)
            .await
            .unwrap();
        until(&mut rx, |s| s.below_composer.is_empty()).await;
        within("shutdown", second.shutdown()).await.unwrap();
    }

    #[tokio::test]
    async fn dropped_consumer_ends_the_watch_task() {
        let dir = tempfile::tempdir().unwrap();
        let app = running(dir.path()).await;
        let base = app.debug_slots_watchers();
        let mut rx = watch_slots(&app, "1");
        until(&mut rx, |s| s.conversation_id == "1").await;
        assert_eq!(app.debug_slots_watchers(), base + 1);
        drop(rx);
        // The task learns of it on the next change.
        app.debug_slot_set(SlotName::Status, "demo", "k", None, Some(text("x")))
            .await
            .unwrap();
        within("task ends", async {
            while app.debug_slots_watchers() > base {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await;
        within("shutdown", app.shutdown()).await.unwrap();
    }
}
