//! `device_read` and list results (Phase 6b Task 1; design "Host functions", "The result
//! contract" step 4; B19; P6, P9, P10; preflight H1–H3, H9, H10): the test source
//! `/device/test-items` on a `RecordingDevice`, with Settings grants on items 1 and 2.

use crate::common;

use common::{spec, test_config, within};

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use pidroid_core::agent::{Agent, AgentError};
use pidroid_core::broker::capability::Mode;
use pidroid_core::broker::path::{self, Verb};
use pidroid_core::broker::{GrantScope, ManualClock};
use pidroid_core::device::decl::sources;
use pidroid_core::device::result::{check_reply, DeviceError, ListCheck};
use pidroid_core::device::RecordingDevice;
use serde_json::{json, Value};

/// 2026-11-27 12:00 UTC.
const NOON: u64 = 1_795_780_800_000;
const SOURCE: &str = "/device/test-items";
const HOUR_MS: u64 = 3_600_000;

/// An agent whose device answers the test source with `reply`, with Always grants on `items`;
/// its manual clock, to step past the source's 3-an-hour rate.
async fn agent_with(
    dir: &Path,
    items: &[&str],
    reply: impl Fn(&str, &Value) -> String + Send + Sync + 'static,
) -> (Agent, Arc<RecordingDevice>, Arc<ManualClock>) {
    let device = Arc::new(RecordingDevice::default().with_source(SOURCE, reply));
    let clock = Arc::new(ManualClock::new(NOON));
    let mut cfg = test_config(dir, "http://127.0.0.1:9");
    cfg.device = Some(device.clone());
    cfg.clock = clock.clone();
    let agent = within("start", async {
        loop {
            match Agent::start(cfg.clone()).await {
                Err(AgentError::DataDirLocked) => {
                    tokio::time::sleep(Duration::from_millis(20)).await
                }
                res => return res.unwrap(),
            }
        }
    })
    .await;
    for id in items {
        agent
            .grants()
            .set(spec(
                Verb::Read,
                path::parse(&format!("{SOURCE}/{id}")).unwrap(),
                Mode::Allow,
                GrantScope::Always,
            ))
            .unwrap();
    }
    (agent, device, clock)
}

/// Host function `function` with `{ext: "device", path, args}`; the clock then moves an hour on
/// (the test source allows 3 calls an hour).
async fn host(
    agent: &Agent,
    clock: &ManualClock,
    function: &str,
    path: &str,
    args: Value,
) -> Result<Value, DeviceError> {
    let json = json!({"ext": "device", "path": path, "args": args}).to_string();
    let out = agent
        .debug_device_host()
        .await
        .host_call_for_test(function, &json)
        .await;
    clock.advance_ms(HOUR_MS);
    out
}

async fn read(agent: &Agent, clock: &ManualClock, args: Value) -> Result<Value, DeviceError> {
    host(agent, clock, "device_read", SOURCE, args).await
}

fn calls(device: &RecordingDevice) -> Vec<(String, Value)> {
    device
        .calls
        .lock()
        .unwrap()
        .iter()
        .map(|(_, op, args)| (op.clone(), args.clone()))
        .collect()
}

fn verb_refused() -> DeviceError {
    DeviceError::InvalidArgs {
        arg: "op".into(),
        rule: "verb".into(),
    }
}

/// A `list` entry for item `id`.
fn listed(id: &str) -> Value {
    json!({"id": id, "name": format!("Item {id}"), "visible": true})
}

/// A `rows` entry for item `id`.
fn row(id: &str) -> Value {
    json!({"item": id, "name": format!("Row {id}")})
}

async fn close(agent: Agent) {
    within("close", agent.close()).await.unwrap();
}

/// `device_read` runs read ops; `device_call` refuses them and `device_read` refuses call ops,
/// both `invalid_args {arg: "op", rule: "verb"}`, before Kotlin.
#[tokio::test]
async fn read_host_fn_runs_reads() {
    let dir = tempfile::tempdir().unwrap();
    let (agent, device, clock) = agent_with(dir.path(), &["1", "2"], |op, args| match op {
        "items" => json!({"read": args["items"]}).to_string(),
        _ => r#"{"error":"unsupported"}"#.into(),
    })
    .await;
    let items = json!({"op": "items", "items": ["1"]});
    assert_eq!(
        read(&agent, &clock, items.clone()).await.unwrap(),
        json!({"read": ["1"]})
    );
    assert_eq!(
        host(&agent, &clock, "device_call", SOURCE, items)
            .await
            .unwrap_err(),
        verb_refused()
    );
    let share = json!({"op": "share", "text": "hi"});
    assert_eq!(
        host(&agent, &clock, "device_read", "/device/share", share)
            .await
            .unwrap_err(),
        verb_refused()
    );
    assert_eq!(calls(&device).len(), 1, "only the read reached Kotlin");
    close(agent).await;
}

/// A directory read: Kotlin lists items 1–4, the call covers 1 and 2; the others are dropped
/// and counted in `notAllowed` (P6).
#[tokio::test]
async fn directory_read_drops_uncovered() {
    let dir = tempfile::tempdir().unwrap();
    let (agent, device, clock) = agent_with(dir.path(), &["1", "2"], |_, _| {
        json!({"items": [listed("1"), listed("2"), listed("3"), listed("4")],
               "truncated": false, "notes": []})
        .to_string()
    })
    .await;
    let out = read(&agent, &clock, json!({"op": "list"})).await.unwrap();
    assert_eq!(
        out,
        json!({"items": [listed("1"), listed("2")], "notAllowed": 2, "truncated": false,
               "notes": []})
    );
    // The list op takes no itemsArg: Kotlin is given no ids.
    assert_eq!(calls(&device), vec![("list".to_string(), json!({}))]);
    close(agent).await;
}

/// An items list: an entry for an item Kotlin was not given is dropped, as is one for a
/// covered item the call did not name.
#[tokio::test]
async fn items_entries_outside_grant_dropped() {
    let dir = tempfile::tempdir().unwrap();
    let (agent, device, clock) = agent_with(dir.path(), &["1", "2"], |_, _| {
        json!({"rows": [row("1"), row("3"), row("2")], "truncated": false, "notes": []}).to_string()
    })
    .await;
    let all = read(&agent, &clock, json!({"op": "rows"})).await.unwrap();
    assert_eq!(all["rows"], json!([row("1"), row("2")]));
    let named = read(&agent, &clock, json!({"op": "rows", "items": ["1"]}))
        .await
        .unwrap();
    assert_eq!(named["rows"], json!([row("1")]));
    assert_eq!(
        calls(&device),
        vec![
            ("rows".to_string(), json!({"items": ["1", "2"]})),
            ("rows".to_string(), json!({"items": ["1"]})),
        ]
    );
    close(agent).await;
}

/// Entries failing the entry schema, or naming no item (H10), are dropped and counted in one
/// `invalid` note after Kotlin's notes.
#[tokio::test]
async fn invalid_entries_counted() {
    let dir = tempfile::tempdir().unwrap();
    let (agent, _, clock) = agent_with(dir.path(), &["1", "2"], |_, _| {
        json!({"rows": [row("1"), {"item": "2"}, {"item": "1", "name": 7}, row("2")],
               "truncated": false, "notes": [{"kind": "gone", "items": ["9"]}]})
        .to_string()
    })
    .await;
    let out = read(&agent, &clock, json!({"op": "rows"})).await.unwrap();
    assert_eq!(out["rows"], json!([row("1"), row("2")]));
    assert_eq!(
        out["notes"],
        json!([{"kind": "gone", "items": ["9"]}, {"kind": "invalid", "count": 2}])
    );
    close(agent).await;
}

/// An entry with no item, an empty one, or one of the wrong type, names no item (H10): it is
/// dropped as invalid, never as uncovered.
#[tokio::test]
async fn entries_without_item_invalid() {
    let dir = tempfile::tempdir().unwrap();
    let (agent, _, clock) = agent_with(dir.path(), &["1", "2"], |_, _| {
        json!({"items": [listed("1"), {"name": "No id", "visible": true},
                         {"id": "", "name": "Empty", "visible": true},
                         {"id": 2, "name": "Number", "visible": true}, listed("3")]})
        .to_string()
    })
    .await;
    let out = read(&agent, &clock, json!({"op": "list"})).await.unwrap();
    assert_eq!(out["items"], json!([listed("1")]));
    assert_eq!(out["notAllowed"], 1);
    assert_eq!(out["notes"], json!([{"kind": "invalid", "count": 3}]));
    close(agent).await;
}

/// `min(maxRows, limit)` entries are kept and `truncated` is Kotlin's or Rust's cut; an
/// omitted limit is the argument's declared default (H9).
#[tokio::test]
async fn max_rows_and_limit_truncate() {
    let dir = tempfile::tempdir().unwrap();
    let ids: Vec<String> = (1..=60).map(|n| n.to_string()).collect();
    let refs: Vec<&str> = ids.iter().map(String::as_str).collect();
    let (agent, _, clock) = agent_with(dir.path(), &refs, |_, args| {
        let rows: Vec<Value> = args["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|id| row(id.as_str().unwrap()))
            .collect();
        let small = rows.len() < 5;
        json!({"rows": rows, "truncated": small, "notes": []}).to_string()
    })
    .await;
    let out = read(&agent, &clock, json!({"op": "rows"})).await.unwrap();
    let rows = out["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 50);
    assert_eq!(rows[0], row("1"));
    assert_eq!(rows[49], row("50"));
    assert_eq!(out["truncated"], true);
    let ten = read(&agent, &clock, json!({"op": "rows", "limit": 10}))
        .await
        .unwrap();
    assert_eq!(ten["rows"].as_array().unwrap().len(), 10);
    assert_eq!(ten["truncated"], true);
    // Kotlin's own cut on three entries passes through.
    let three = read(
        &agent,
        &clock,
        json!({"op": "rows", "items": ["1", "2", "3"]}),
    )
    .await
    .unwrap();
    assert_eq!(three["rows"].as_array().unwrap().len(), 3);
    assert_eq!(three["truncated"], true);
    close(agent).await;
}

/// P10, H1: a list reply with neither `truncated` nor `notes` resolves with `false` and `[]`.
#[tokio::test]
async fn fields_always_written() {
    let dir = tempfile::tempdir().unwrap();
    let (agent, _, clock) = agent_with(dir.path(), &["1", "2"], |op, _| match op {
        "list" => json!({"items": [listed("1"), listed("2")]}).to_string(),
        _ => json!({"rows": [row("1")]}).to_string(),
    })
    .await;
    let list = read(&agent, &clock, json!({"op": "list"})).await.unwrap();
    assert_eq!(
        list,
        json!({"items": [listed("1"), listed("2")], "notAllowed": 0, "truncated": false,
               "notes": []})
    );
    let rows = read(&agent, &clock, json!({"op": "rows"})).await.unwrap();
    assert_eq!(
        rows,
        json!({"rows": [row("1")], "truncated": false, "notes": []})
    );
    close(agent).await;
}

/// H1: with no call (the picker's list), the fields are written too and nothing is dropped.
#[test]
fn fields_written_without_a_call() {
    let src = sources().get(SOURCE).unwrap();
    let raw = json!({"items": [listed("1"), listed("3")]}).to_string();
    assert_eq!(
        check_reply(&src.ops["list"], src, &raw, None).unwrap(),
        json!({"items": [listed("1"), listed("3")], "notAllowed": 0, "truncated": false,
               "notes": []})
    );
    // Kotlin's own values are kept.
    let raw =
        json!({"items": [], "truncated": true, "notes": [{"kind": "hidden", "items": ["4"]}]})
            .to_string();
    assert_eq!(
        check_reply(&src.ops["list"], src, &raw, None).unwrap(),
        json!({"items": [], "notAllowed": 0, "truncated": true,
               "notes": [{"kind": "hidden", "items": ["4"]}]})
    );
    // With a call, Rust's count replaces whatever Kotlin wrote there.
    let covered = |id: &str| id == "1";
    let check = ListCheck {
        covered: &covered,
        limit: None,
    };
    let raw = json!({"items": [listed("1"), listed("3")], "notAllowed": 9}).to_string();
    assert_eq!(
        check_reply(&src.ops["list"], src, &raw, Some(&check)).unwrap()["notAllowed"],
        1
    );
}

/// P9, H3: a single result names its call's item, or the call fails closed.
#[tokio::test]
async fn single_result_item_checked() {
    let dir = tempfile::tempdir().unwrap();
    let (agent, _, clock) = agent_with(dir.path(), &["1", "2"], |_, args| {
        match args["entry"].as_str().unwrap() {
            "7" => json!({"item": "3", "id": "7", "text": "t"}),
            "8" => json!({"id": "8", "text": "t"}),
            "9" => json!({"item": 2, "id": "9", "text": "t"}),
            _ => json!({"item": "2", "id": "10", "text": "t"}),
        }
        .to_string()
    })
    .await;
    let entry = |e: &str| json!({"op": "entry", "item": "2", "entry": e});
    for e in ["7", "8", "9"] {
        assert_eq!(
            read(&agent, &clock, entry(e)).await.unwrap_err(),
            DeviceError::DeviceError {
                detail: "reply names another item".into()
            },
            "entry {e}"
        );
    }
    assert_eq!(
        read(&agent, &clock, entry("10")).await.unwrap(),
        json!({"item": "2", "id": "10", "text": "t"})
    );
    // An entry of item 1 answered as item 2: 1 is covered too, but it is not the call's item.
    let other = read(
        &agent,
        &clock,
        json!({"op": "entry", "item": "1", "entry": "10"}),
    )
    .await
    .unwrap_err();
    assert_eq!(
        other,
        DeviceError::DeviceError {
            detail: "reply names another item".into()
        }
    );
    close(agent).await;
}

/// Design "Audit": `DeviceRead` counts the rows and the cut of the checked value.
#[tokio::test]
async fn audit_rows_and_truncated() {
    let dir = tempfile::tempdir().unwrap();
    let ids: Vec<String> = (1..=60).map(|n| n.to_string()).collect();
    let refs: Vec<&str> = ids.iter().map(String::as_str).collect();
    let (agent, _, clock) = agent_with(dir.path(), &refs, |_, args| {
        let rows: Vec<Value> = args["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|id| row(id.as_str().unwrap()))
            .collect();
        json!({"rows": rows}).to_string()
    })
    .await;
    read(&agent, &clock, json!({"op": "rows"})).await.unwrap();
    let rows: Vec<(Option<String>, Value)> = agent
        .debug_audit_tail(1000)
        .into_iter()
        .filter(|r| r.kind == "DeviceRead")
        .map(|r| (r.ext, r.detail))
        .collect();
    assert_eq!(rows.len(), 1, "{rows:?}");
    let (ext, detail) = &rows[0];
    assert_eq!(ext.as_deref(), Some("device"));
    assert_eq!(
        (
            detail["op"].clone(),
            detail["rows"].clone(),
            detail["truncated"].clone()
        ),
        (json!("rows"), json!(50), json!(true))
    );
    close(agent).await;
}
