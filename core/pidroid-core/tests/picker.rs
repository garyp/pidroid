//! The generic picker (Phase 6a Task 7; design "The generic picker", "What an answer mints";
//! B13, B19, B20, B21, B34, B35; P27, P31; preflight H19, H20): a request on a source with
//! choices that asks lists the source's items through Kotlin and files one card carrying an
//! MCP elicitation schema of the uncovered items, with the covered ones beside it; its answer
//! mints one grant per ticked item. The test source `/device/test-items` lists items 1–4 (item 4
//! not visible, so not preselected).

use crate::common;

use common::{end_task, gate, spec, test_config, within};

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use pidroid_core::agent::{Agent, AgentConfig, AgentError};
use pidroid_core::broker::capability::Mode;
use pidroid_core::broker::path::{self, Match, Verb};
use pidroid_core::broker::{
    ApprovalAnswer, ApprovalId, BrokerError, Covered, Grant, GrantScope, ManualClock,
    PendingApproval,
};
use pidroid_core::device::result::DeviceError;
use pidroid_core::device::RecordingDevice;
use pidroid_core::policy::NoticeKind;
use serde_json::{json, Value};
use test_support::ScriptedServer;

/// 2026-11-27 12:00 UTC.
const NOON: u64 = 1_795_780_800_000;
const SOURCE: &str = "/device/test-items";

/// Items 1–4: `Alpha`, `Beta` (Work), `Gamma`, `Delta` (Home); `Delta` is not visible.
fn four_items() -> Value {
    json!({"items": [
        {"id": "1", "name": "Alpha", "group": "Work", "visible": true},
        {"id": "2", "name": "Beta", "group": "Work", "visible": true},
        {"id": "3", "name": "Gamma", "group": "Home", "visible": true},
        {"id": "4", "name": "Delta", "group": "Home", "visible": false},
    ]})
}

/// Kotlin's test source: `list` answers `list`, `items` echoes its ids, `entry` its entry.
fn device_with(list: Value) -> Arc<RecordingDevice> {
    Arc::new(
        RecordingDevice::default().with_source(SOURCE, move |op, args| match op {
            "list" => list.to_string(),
            "items" => json!({"read": args["items"]}).to_string(),
            "entry" => json!({"item": args["item"], "id": args["entry"], "text": "hi"}).to_string(),
            _ => r#"{"error":"unsupported"}"#.into(),
        }),
    )
}

fn config_with(dir: &Path, model: &ScriptedServer, device: Arc<RecordingDevice>) -> AgentConfig {
    let mut cfg = test_config(dir, &model.origin());
    cfg.device = Some(device);
    cfg.clock = Arc::new(ManualClock::new(NOON));
    cfg
}

async fn start(cfg: AgentConfig) -> Agent {
    within("start", async {
        loop {
            match Agent::start(cfg.clone()).await {
                Err(AgentError::DataDirLocked) => {
                    tokio::time::sleep(Duration::from_millis(20)).await
                }
                res => return res.unwrap(),
            }
        }
    })
    .await
}

/// A started agent whose device lists `list`, and its device.
async fn agent_listing(
    dir: &Path,
    model: &ScriptedServer,
    list: Value,
) -> (Agent, Arc<RecordingDevice>) {
    let device = device_with(list);
    (start(config_with(dir, model, device.clone())).await, device)
}

fn items(ids: &[&str]) -> Value {
    json!({"verb": "read", "path": SOURCE, "args": {"op": "items", "items": ids}})
}

fn entry(item: &str, entry: &str) -> Value {
    json!({"verb": "read", "path": SOURCE, "args": {"op": "entry", "item": item, "entry": entry}})
}

/// The Settings grant `read /device/test-items/<id>` in `scope`.
fn allow_item(agent: &Agent, id: &str, scope: GrantScope) -> i64 {
    agent
        .grants()
        .set(spec(
            Verb::Read,
            path::parse(&format!("{SOURCE}/{id}")).unwrap(),
            Mode::Allow,
            scope,
        ))
        .unwrap()
}

/// A read through the generic flow, for tool call lease token `call`.
async fn read(agent: &Agent, call: Option<&str>, args: Value) -> Result<Value, DeviceError> {
    agent
        .debug_device_host()
        .await
        .run_for_test(Verb::Read, call, SOURCE, args)
        .await
}

/// The lease token of a live tool call `task` that declares nothing.
async fn live(agent: &Agent, task: &str) -> String {
    let v = gate(agent, task, json!([])).await;
    v["lease"].as_str().unwrap().to_owned()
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

fn pending(agent: &Agent) -> Vec<PendingApproval> {
    agent.approvals().pending().unwrap()
}

/// The one pending card, once filed.
async fn one_card(agent: &Agent) -> PendingApproval {
    within("a card", async {
        loop {
            let p = pending(agent);
            if let Some(card) = p.first() {
                assert_eq!(p.len(), 1, "{p:?}");
                return card.clone();
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
}

fn asked(v: &Value) -> ApprovalId {
    assert_eq!(v["verdict"], "ask", "{v}");
    ApprovalId(v["approvalId"].as_str().unwrap().to_owned())
}

/// The schema's option ids and titles, its default and `maxItems`.
fn options(card: &PendingApproval) -> (Vec<(String, String)>, Value, Value) {
    let picker = card.picker.as_ref().expect("a picker card");
    let items = &picker.schema["properties"]["items"];
    let opts = items["items"]["anyOf"]
        .as_array()
        .unwrap()
        .iter()
        .map(|o| {
            (
                o["const"].as_str().unwrap().to_owned(),
                o["title"].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    (opts, items["default"].clone(), items["maxItems"].clone())
}

fn opts(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    pairs
        .iter()
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect()
}

/// The item grants: `(path, scope, label)`, oldest first.
fn item_grants(agent: &Agent) -> Vec<Grant> {
    agent
        .grants()
        .list()
        .unwrap()
        .into_iter()
        .filter(|g| g.path.as_str().starts_with(SOURCE))
        .collect()
}

async fn answer_picked(
    agent: &Agent,
    id: &ApprovalId,
    scope: GrantScope,
    ids: &[&str],
) -> Result<(), BrokerError> {
    let ids: Vec<String> = ids.iter().map(|s| s.to_string()).collect();
    agent.approvals().answer_picked(id, scope, &ids).await
}

async fn close(agent: Agent) {
    within("close", agent.close()).await.unwrap();
}

/// The gate files one picker card: the uncovered items in the schema, the named ones ticked;
/// Kotlin saw only `list`.
#[tokio::test]
async fn gate_files_picker_card() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let (agent, device) = agent_listing(dir.path(), &model, four_items()).await;
    asked(&gate(&agent, "t1", json!([items(&["1", "2"])])).await);
    let card = one_card(&agent).await;
    let picker = card.picker.clone().unwrap();
    assert_eq!(picker.title, "Items it may read");
    assert!(picker.covered.is_empty());
    assert_eq!(
        picker.schema,
        json!({
            "type": "object",
            "properties": {"items": {
                "type": "array",
                "title": "Items it may read",
                "minItems": 1,
                "maxItems": 5,
                "items": {"anyOf": [
                    {"const": "1", "title": "Alpha · Work", "x-label": "Alpha"},
                    {"const": "2", "title": "Beta · Work", "x-label": "Beta"},
                    {"const": "3", "title": "Gamma · Home", "x-label": "Gamma"},
                    {"const": "4", "title": "Delta · Home", "x-label": "Delta"},
                ]},
                "default": ["1", "2"],
            }},
            "required": ["items"],
        })
    );
    assert_eq!(card.what, "write wants to read test items");
    assert_eq!(calls(&device), vec![("list".to_string(), json!({}))]);
    close(agent).await;
}

/// A partial pick mints one grant for the picked item, labelled, and the waiting call runs on
/// the request's items that are covered now: Kotlin's `items` call carries only those.
#[tokio::test]
async fn partial_pick_runs_on_intersection() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let (agent, device) = agent_listing(dir.path(), &model, four_items()).await;
    let id = asked(&gate(&agent, "t1", json!([items(&["1", "2"])])).await);
    answer_picked(&agent, &id, GrantScope::Always, &["1"])
        .await
        .unwrap();
    let grants = item_grants(&agent);
    assert_eq!(grants.len(), 1, "{grants:?}");
    let g = &grants[0];
    assert_eq!(
        (g.verb, g.path.as_str(), g.matching, g.mode, g.scope),
        (
            Verb::Read,
            "/device/test-items/1",
            Match::Prefix,
            Mode::Allow,
            GrantScope::Always
        )
    );
    assert_eq!(g.label.as_deref(), Some("Alpha"));
    assert_eq!(g.args_pin, None);
    // The waiting call is let through, and runs on item 1 only.
    let v = gate(&agent, "t1", json!([items(&["1", "2"])])).await;
    assert_eq!(v["verdict"], "allow", "{v}");
    let lease = v["lease"].as_str().unwrap();
    let out = read(&agent, Some(lease), items(&["1", "2"])["args"].clone())
        .await
        .unwrap();
    assert_eq!(out, json!({"read": ["1"]}));
    assert_eq!(
        calls(&device),
        vec![
            ("list".to_string(), json!({})),
            ("items".to_string(), json!({"items": ["1"]})),
        ]
    );
    assert!(pending(&agent).is_empty());
    close(agent).await;
}

/// B34, H20: covered items are listed beside the schema with their scope and cannot be picked;
/// a pick adds a grant and leaves the covered one as it was; a Deny, whatever its scope, is a
/// deny lease for that call only and leaves every item grant.
#[tokio::test]
async fn picker_only_adds() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let (agent, _) = agent_listing(dir.path(), &model, four_items()).await;
    let one = allow_item(&agent, "1", GrantScope::OneHour);
    let before = agent.grants().list().unwrap();
    let id = asked(&gate(&agent, "t1", json!([items(&["1", "2"])])).await);
    let card = one_card(&agent).await;
    assert_eq!(
        card.picker.as_ref().unwrap().covered,
        vec![Covered {
            id: "1".into(),
            title: "Alpha · Work".into(),
            scope: "Allowed · 1 hour".into()
        }]
    );
    let (opts_shown, default, _) = options(&card);
    assert_eq!(
        opts_shown,
        opts(&[
            ("2", "Beta · Work"),
            ("3", "Gamma · Home"),
            ("4", "Delta · Home")
        ])
    );
    assert_eq!(default, json!(["2"]));
    assert!(matches!(
        answer_picked(&agent, &id, GrantScope::Always, &["1"]).await,
        Err(BrokerError::InvalidGrant(_))
    ));
    answer_picked(&agent, &id, GrantScope::Always, &["2"])
        .await
        .unwrap();
    let after = agent.grants().list().unwrap();
    assert_eq!(after.len(), 2, "{after:?}");
    assert_eq!(
        after[0], before[0],
        "item 1's grant and expiry are unchanged"
    );
    assert_eq!(after[0].id, one);
    assert_eq!(after[1].path.as_str(), "/device/test-items/2");
    // A Deny with a lasting scope: a deny lease on that call only.
    let id = asked(&gate(&agent, "t2", json!([items(&["3"])])).await);
    agent
        .approvals()
        .answer(&id, ApprovalAnswer::Deny(GrantScope::Always))
        .await
        .unwrap();
    let denied = gate(&agent, "t2", json!([items(&["3"])])).await;
    assert_eq!(denied["verdict"], "deny", "{denied}");
    let lasting: Vec<Grant> = agent
        .grants()
        .list()
        .unwrap()
        .into_iter()
        .filter(|g| g.scope != GrantScope::Once)
        .collect();
    assert_eq!(lasting, after, "the Deny minted no lasting grant");
    let deny = agent
        .grants()
        .list()
        .unwrap()
        .into_iter()
        .find(|g| g.mode == Mode::Deny)
        .unwrap();
    assert_eq!((deny.path.as_str(), deny.scope), (SOURCE, GrantScope::Once));
    // The next call reads item 1 with no card.
    let v = gate(&agent, "t3", json!([items(&["1"])])).await;
    assert_eq!(v["verdict"], "allow", "{v}");
    close(agent).await;
}

/// An id not on the card, or a covered one, refuses the answer: nothing is minted and the
/// card stays.
#[tokio::test]
async fn unknown_or_covered_id_refused() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let (agent, _) = agent_listing(dir.path(), &model, four_items()).await;
    allow_item(&agent, "1", GrantScope::Always);
    let id = asked(&gate(&agent, "t1", json!([items(&["1", "2"])])).await);
    for ids in [&["9"][..], &["1"], &["2", "1"], &["x"]] {
        let res = answer_picked(&agent, &id, GrantScope::Always, ids).await;
        assert!(
            matches!(res, Err(BrokerError::InvalidGrant(_))),
            "{ids:?}: {res:?}"
        );
    }
    assert_eq!(item_grants(&agent).len(), 1);
    assert_eq!(pending(&agent).len(), 1);
    close(agent).await;
}

/// At least one item is picked, and at most `maxItems`.
#[tokio::test]
async fn empty_pick_refused() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let (agent, _) = agent_listing(dir.path(), &model, four_items()).await;
    let id = asked(&gate(&agent, "t1", json!([items(&["1"])])).await);
    let res = answer_picked(&agent, &id, GrantScope::Always, &[]).await;
    assert!(matches!(res, Err(BrokerError::InvalidGrant(_))), "{res:?}");
    assert!(item_grants(&agent).is_empty());
    assert_eq!(pending(&agent).len(), 1);
    // A picker answer on a card without a picker is refused too.
    let other = asked(
        &gate(
            &agent,
            "t2",
            json!([{"verb": "write", "path": "/fs/files/a.md"}]),
        )
        .await,
    );
    let res = answer_picked(&agent, &other, GrantScope::Always, &["1"]).await;
    assert!(matches!(res, Err(BrokerError::InvalidGrant(_))), "{res:?}");
    close(agent).await;
}

/// A plain Allow takes the schema's default: with no item named the preselected ones (visible
/// items), else the named uncovered ones.
#[tokio::test]
async fn plain_allow_takes_defaults() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let (agent, _) = agent_listing(dir.path(), &model, four_items()).await;
    let unnamed = json!({"verb": "read", "path": SOURCE, "args": {"op": "items"}});
    let id = asked(&gate(&agent, "t1", json!([unnamed])).await);
    let card = one_card(&agent).await;
    let (shown, default, _) = options(&card);
    assert_eq!(shown.len(), 4);
    assert_eq!(default, json!(["1", "2", "3"]));
    agent
        .approvals()
        .answer(&id, ApprovalAnswer::Allow(GrantScope::OneHour))
        .await
        .unwrap();
    let id = asked(&gate(&agent, "t2", json!([items(&["2", "4"])])).await);
    let card = one_card(&agent).await;
    let (shown, default, _) = options(&card);
    assert_eq!(shown, opts(&[("4", "Delta · Home")]));
    assert_eq!(default, json!(["4"]));
    agent
        .approvals()
        .answer(&id, ApprovalAnswer::Allow(GrantScope::Always))
        .await
        .unwrap();
    let grants: Vec<(String, GrantScope)> = item_grants(&agent)
        .iter()
        .map(|g| (g.path.to_string(), g.scope))
        .collect();
    assert_eq!(
        grants,
        [
            ("/device/test-items/1".to_string(), GrantScope::OneHour),
            ("/device/test-items/2".to_string(), GrantScope::OneHour),
            ("/device/test-items/3".to_string(), GrantScope::OneHour),
            ("/device/test-items/4".to_string(), GrantScope::Always),
        ]
    );
    let mut audit: Vec<Value> = agent
        .debug_audit_tail(100)
        .into_iter()
        .filter(|r| r.kind == "ApprovalAnswered")
        .map(|r| r.detail["picked"].clone())
        .collect();
    audit.reverse();
    assert_eq!(audit, [json!(3), json!(1)]);
    close(agent).await;
}

/// P27: Once mints one lease per item, `read <itemPath>` with no args pin; the call reads under
/// them, and they end with the call.
#[tokio::test]
async fn once_mints_lease_per_item() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let (agent, _) = agent_listing(dir.path(), &model, four_items()).await;
    let id = asked(&gate(&agent, "t1", json!([items(&["1", "2"])])).await);
    answer_picked(&agent, &id, GrantScope::Once, &["1", "2"])
        .await
        .unwrap();
    let leases = item_grants(&agent);
    assert_eq!(leases.len(), 2);
    for (g, want) in leases
        .iter()
        .zip(["/device/test-items/1", "/device/test-items/2"])
    {
        assert_eq!(
            (g.path.as_str(), g.matching, g.scope, g.args_pin.as_deref()),
            (want, Match::Prefix, GrantScope::Once, None)
        );
    }
    let v = gate(&agent, "t1", json!([items(&["1", "2"])])).await;
    let lease = v["lease"].as_str().unwrap().to_owned();
    // Any read of the leased items in this call, with other arguments too.
    for ids in [&["1", "2"][..], &["2"]] {
        read(&agent, Some(&lease), items(ids)["args"].clone())
            .await
            .unwrap();
    }
    end_task(&agent, "t1").await;
    assert!(item_grants(&agent).iter().all(|g| g.consumed));
    let err = read(&agent, None, items(&["1"])["args"].clone())
        .await
        .unwrap_err();
    assert!(
        matches!(err, DeviceError::CapabilityRequired { .. }),
        "{err:?}"
    );
    close(agent).await;
}

/// B20: a request naming no item runs on the covered items, with Rust's ids for Kotlin.
#[tokio::test]
async fn none_named_some_covered_runs_on_covered() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let (agent, device) = agent_listing(dir.path(), &model, four_items()).await;
    allow_item(&agent, "3", GrantScope::Always);
    allow_item(&agent, "1", GrantScope::Always);
    let out = read(&agent, None, json!({"op": "items"})).await.unwrap();
    assert_eq!(out, json!({"read": ["1", "3"]}));
    assert_eq!(
        calls(&device),
        vec![("items".to_string(), json!({"items": ["1", "3"]}))]
    );
    // The gate lets such a call run, and a list op is covered too (B19, 6a share).
    let v = gate(
        &agent,
        "t1",
        json!([{"verb": "read", "path": SOURCE, "args": {"op": "list"}}]),
    )
    .await;
    assert_eq!(v["verdict"], "allow", "{v}");
    assert!(pending(&agent).is_empty());
    close(agent).await;
}

/// Every named item covered: the call runs, with no card and no list.
#[tokio::test]
async fn named_all_covered_runs_without_card() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let (agent, device) = agent_listing(dir.path(), &model, four_items()).await;
    allow_item(&agent, "1", GrantScope::Always);
    allow_item(&agent, "2", GrantScope::OneHour);
    let v = gate(&agent, "t1", json!([items(&["2", "1"])])).await;
    assert_eq!(v["verdict"], "allow", "{v}");
    let lease = v["lease"].as_str().unwrap();
    let out = read(&agent, Some(lease), items(&["2", "1"])["args"].clone())
        .await
        .unwrap();
    assert_eq!(out, json!({"read": ["2", "1"]}));
    assert_eq!(
        calls(&device),
        vec![("items".to_string(), json!({"items": ["2", "1"]}))]
    );
    assert!(pending(&agent).is_empty());
    close(agent).await;
}

/// A named uncovered item starts ticked; a covered one is listed beside the schema.
#[tokio::test]
async fn named_uncovered_preticked() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let (agent, _) = agent_listing(dir.path(), &model, four_items()).await;
    allow_item(&agent, "1", GrantScope::Always);
    asked(&gate(&agent, "t1", json!([items(&["1", "4"])])).await);
    let card = one_card(&agent).await;
    let (_, default, _) = options(&card);
    assert_eq!(default, json!(["4"]), "named, though not visible");
    let covered = &card.picker.as_ref().unwrap().covered;
    assert_eq!(covered.len(), 1);
    assert_eq!(covered[0].scope, "Allowed · Always");
    close(agent).await;
}

/// B35: an uncovered templated path opens the picker with its item ticked; the answer mints the
/// item grant, never one below it, and covers the item's other entries.
#[tokio::test]
async fn templated_entry_preticks_item() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let (agent, device) = agent_listing(dir.path(), &model, four_items()).await;
    let id = asked(&gate(&agent, "t1", json!([entry("3", "9")])).await);
    let card = one_card(&agent).await;
    let (_, default, _) = options(&card);
    assert_eq!(default, json!(["3"]));
    agent
        .approvals()
        .answer(&id, ApprovalAnswer::Allow(GrantScope::Always))
        .await
        .unwrap();
    let paths: Vec<String> = agent
        .grants()
        .list()
        .unwrap()
        .iter()
        .map(|g| g.path.to_string())
        .collect();
    assert_eq!(paths, ["/device/test-items/3"]);
    assert_eq!(
        gate(&agent, "t1", json!([entry("3", "9")])).await["verdict"],
        "allow"
    );
    let v = gate(&agent, "t2", json!([entry("3", "10")])).await;
    assert_eq!(v["verdict"], "allow", "{v}");
    let out = read(&agent, None, entry("3", "10")["args"].clone())
        .await
        .unwrap();
    assert_eq!(out, json!({"item": "3", "id": "10", "text": "hi"}));
    assert_eq!(calls(&device).len(), 2, "one list, one entry");
    close(agent).await;
}

/// Android's permission is off at the choices call: the call fails `permission_off`, one
/// notice a local day, no card.
#[tokio::test]
async fn permission_off_at_choices() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let (agent, _) = agent_listing(dir.path(), &model, json!({"error": "permission"})).await;
    for task in ["t1", "t2"] {
        let v = gate(&agent, task, json!([items(&["1"])])).await;
        assert_eq!(v["verdict"], "invalid", "{v}");
        assert_eq!(
            v["detail"],
            r#"DeviceError {"code":"permission_off","source":"/device/test-items","permission":"app.pidroid.permission.TEST_ITEMS"}"#
        );
    }
    let lease = live(&agent, "t3").await;
    let err = read(&agent, Some(&lease), items(&["1"])["args"].clone())
        .await
        .unwrap_err();
    assert!(matches!(err, DeviceError::PermissionOff { .. }), "{err:?}");
    let off: Vec<_> = agent
        .notices()
        .unwrap()
        .into_iter()
        .filter(|n| n.kind == NoticeKind::DevicePermissionOff)
        .collect();
    assert_eq!(off.len(), 1);
    assert!(pending(&agent).is_empty());
    close(agent).await;
}

/// A pick that does not meet the request's named items fails `none_allowed` with them.
#[tokio::test]
async fn empty_intersection_none_allowed() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let (agent, device) = agent_listing(dir.path(), &model, four_items()).await;
    allow_item(&agent, "1", GrantScope::Always);
    let lease = live(&agent, "t1").await;
    let answer = async {
        let card = one_card(&agent).await;
        let res = answer_picked(&agent, &card.id, GrantScope::Always, &["1"]).await;
        assert!(matches!(res, Err(BrokerError::InvalidGrant(_))), "{res:?}");
        answer_picked(&agent, &card.id, GrantScope::Always, &["4"])
            .await
            .unwrap();
    };
    let (res, ()) = tokio::join!(
        within(
            "the read",
            read(&agent, Some(&lease), items(&["2", "3"])["args"].clone())
        ),
        answer
    );
    assert_eq!(
        res.unwrap_err(),
        DeviceError::NoneAllowed {
            items: vec!["2".into(), "3".into()]
        }
    );
    // The gate says the same for a declared request.
    let id = asked(&gate(&agent, "t2", json!([items(&["2"])])).await);
    answer_picked(&agent, &id, GrantScope::Once, &["3"])
        .await
        .unwrap();
    let v = gate(&agent, "t2", json!([items(&["2"])])).await;
    assert_eq!(v["verdict"], "invalid", "{v}");
    assert_eq!(
        v["detail"],
        r#"DeviceError {"code":"none_allowed","items":["2"]}"#
    );
    assert!(calls(&device).iter().all(|(op, _)| op == "list"));
    close(agent).await;
}

/// Task 2 m2: only a request whose `askArg` is `true` (P7) may skip its card when no listed item
/// is left to pick. With every listed item covered, an `items` request (no `askArg`) naming 99,
/// which Kotlin never listed, has a picker that would be `NoneAllowed`: it ends `none_allowed`;
/// the gate never answers `allow` for it, files no card, and makes no lease. A `list` with `ask`
/// false and all covered just runs on the grants, as before.
#[tokio::test]
async fn no_ask_arg_none_allowed_never_covered() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let (agent, device) = agent_listing(dir.path(), &model, four_items()).await;
    for id in ["1", "2", "3", "4"] {
        allow_item(&agent, id, GrantScope::Always);
    }
    let v = gate(&agent, "t1", json!([items(&["99"])])).await;
    assert_eq!(v["verdict"], "invalid", "{v}");
    assert_eq!(
        v["detail"],
        r#"DeviceError {"code":"none_allowed","items":["99"]}"#
    );
    assert!(v.get("lease").is_none(), "{v}");
    assert!(pending(&agent).is_empty());
    let v = gate(&agent, "t2", json!([ask_list(false)])).await;
    assert_eq!(v["verdict"], "allow", "{v}");
    assert!(pending(&agent).is_empty());
    assert!(calls(&device).iter().all(|(op, _)| op == "list"));
    close(agent).await;
}

/// A `list` reply failing `test-items/list.json` fails `device_error`, with no card.
#[tokio::test]
async fn bad_list_reply() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let (agent, _) = agent_listing(dir.path(), &model, json!({"items": "none"})).await;
    let v = gate(&agent, "t1", json!([items(&["1"])])).await;
    assert_eq!(v["verdict"], "invalid", "{v}");
    let detail = v["detail"].as_str().unwrap();
    assert!(
        detail.starts_with(r#"DeviceError {"code":"device_error""#),
        "{detail}"
    );
    let lease = live(&agent, "t2").await;
    let err = read(&agent, Some(&lease), items(&["1"])["args"].clone())
        .await
        .unwrap_err();
    assert!(matches!(err, DeviceError::DeviceError { .. }), "{err:?}");
    assert!(pending(&agent).is_empty());
    close(agent).await;
}

/// An undeclaring tool's host call files the same picker card and runs once answered.
#[tokio::test]
async fn ask_on_host_call_files_picker() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let (agent, device) = agent_listing(dir.path(), &model, four_items()).await;
    let lease = live(&agent, "t1").await;
    let answer = async {
        let card = one_card(&agent).await;
        assert_eq!(card.task_id, "t1");
        let (shown, default, max) = options(&card);
        assert_eq!(shown.len(), 4);
        assert_eq!((default, max), (json!(["1", "2"]), json!(5)));
        answer_picked(&agent, &card.id, GrantScope::OneHour, &["1", "2"])
            .await
            .unwrap();
    };
    let (res, ()) = tokio::join!(
        within(
            "the read",
            read(&agent, Some(&lease), items(&["1", "2"])["args"].clone())
        ),
        answer
    );
    assert_eq!(res.unwrap(), json!({"read": ["1", "2"]}));
    assert_eq!(
        calls(&device),
        vec![
            ("list".to_string(), json!({})),
            ("items".to_string(), json!({"items": ["1", "2"]})),
        ]
    );
    // With no live call there is no card to ask on.
    let err = read(&agent, None, items(&["3"])["args"].clone())
        .await
        .unwrap_err();
    assert!(
        matches!(err, DeviceError::CapabilityRequired { .. }),
        "{err:?}"
    );
    close(agent).await;
}

/// Values "Option title": label and detail on one line, cut to 100 characters each, with no
/// card-unsafe character; the grant's label is the label part.
#[tokio::test]
async fn option_titles_cut_and_stripped() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let long = format!("Ab\ncd\u{202E}{}", "x".repeat(150));
    let list =
        json!({"items": [{"id": "1", "name": long, "group": "G\u{200B}1", "visible": true}]});
    let (agent, _) = agent_listing(dir.path(), &model, list).await;
    let id = asked(&gate(&agent, "t1", json!([items(&["1"])])).await);
    let card = one_card(&agent).await;
    let (shown, _, _) = options(&card);
    let label = format!("Ab cd{}…", "x".repeat(94));
    assert_eq!(label.chars().count(), 100);
    assert_eq!(shown, vec![("1".to_string(), format!("{label} · G1"))]);
    answer_picked(&agent, &id, GrantScope::Always, &["1"])
        .await
        .unwrap();
    assert_eq!(
        item_grants(&agent)[0].label.as_deref(),
        Some(label.as_str())
    );
    close(agent).await;
}

/// Review Focus 1: an empty list fails `unsupported` with no card (P31); duplicates keep the
/// first; every uncovered item is offered, past `maxPick` too, and at most `maxPick` start
/// ticked; an empty or control-only label shows the id.
#[tokio::test]
async fn odd_choice_lists() {
    let model = ScriptedServer::start(vec![]).await;
    let dir = tempfile::tempdir().unwrap();
    let (agent, _) = agent_listing(dir.path(), &model, json!({"items": []})).await;
    let v = gate(&agent, "t1", json!([items(&["1"])])).await;
    assert_eq!(
        v["detail"],
        r#"DeviceError {"code":"unsupported","source":"/device/test-items"}"#
    );
    assert!(pending(&agent).is_empty());
    close(agent).await;

    let dir = tempfile::tempdir().unwrap();
    let row = |id: &str, name: &str| json!({"id": id, "name": name, "visible": true});
    let list = json!({"items": [
        row("1", "One"), row("1", "Again"), row("2", ""), row("3", "\n\u{0007}\t"),
        row("x", "Not an id"), row("4", "Four"), row("5", "Five"), row("6", "Six"),
    ]});
    let (agent, _) = agent_listing(dir.path(), &model, list).await;
    asked(
        &gate(
            &agent,
            "t1",
            json!([{"verb": "read", "path": SOURCE, "args": {"op": "list"}}]),
        )
        .await,
    );
    let card = one_card(&agent).await;
    let (shown, default, max) = options(&card);
    assert_eq!(
        shown,
        opts(&[
            ("1", "One"),
            ("2", "2"),
            ("3", "3"),
            ("4", "Four"),
            ("5", "Five"),
            ("6", "Six")
        ])
    );
    assert_eq!((default, max), (json!(["1", "2", "3", "4", "5"]), json!(5)));
    close(agent).await;
}

/// Seven visible items, 1–7.
fn seven_items() -> Value {
    let rows: Vec<Value> = (1..=7)
        .map(|n| json!({"id": n.to_string(), "name": format!("Item {n}"), "visible": true}))
        .collect();
    json!({ "items": rows })
}

/// `maxPick` limits one answer, not the list (final review I1): with the first `maxPick`
/// items covered, a later item is still offered, named items past `maxPick` start ticked, and
/// a pick of it is granted; an answer picking more than `maxPick` is refused.
#[tokio::test]
async fn items_past_max_pick_offered_and_grantable() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let (agent, _) = agent_listing(dir.path(), &model, seven_items()).await;
    let unnamed = json!({"verb": "read", "path": SOURCE, "args": {"op": "items"}});
    let id = asked(&gate(&agent, "t0", json!([unnamed])).await);
    let card = one_card(&agent).await;
    let (shown, default, max) = options(&card);
    assert_eq!(shown.len(), 7);
    assert_eq!((default, max), (json!(["1", "2", "3", "4", "5"]), json!(5)));
    let res = answer_picked(
        &agent,
        &id,
        GrantScope::Always,
        &["1", "2", "3", "4", "5", "6"],
    )
    .await;
    match res {
        Err(BrokerError::InvalidGrant(why)) => assert_eq!(why, "choose at most 5 items"),
        other => panic!("{other:?}"),
    }
    assert!(item_grants(&agent).is_empty());
    assert_eq!(pending(&agent).len(), 1);
    agent
        .approvals()
        .answer(&id, ApprovalAnswer::Allow(GrantScope::Always))
        .await
        .unwrap();
    assert_eq!(item_grants(&agent).len(), 5);

    let id = asked(&gate(&agent, "t1", json!([items(&["7"])])).await);
    let card = one_card(&agent).await;
    let (shown, default, _) = options(&card);
    assert_eq!(shown, opts(&[("6", "Item 6"), ("7", "Item 7")]));
    assert_eq!(default, json!(["7"]));
    assert_eq!(card.picker.as_ref().unwrap().covered.len(), 5);
    answer_picked(&agent, &id, GrantScope::Always, &["7"])
        .await
        .unwrap();
    let paths: Vec<String> = item_grants(&agent)
        .iter()
        .map(|g| g.path.to_string())
        .collect();
    assert!(paths.contains(&format!("{SOURCE}/7")), "{paths:?}");
    assert_eq!(paths.len(), 6);
    let v = gate(&agent, "t2", json!([items(&["7", "1"])])).await;
    assert_eq!(v["verdict"], "allow", "{v}");
    close(agent).await;
}

/// Review Focus 4: a call declaring a choices request and an ordinary one asks on two cards;
/// the picker's answer mints only item grants and never covers the other request.
#[tokio::test]
async fn two_requests_one_picker() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let (agent, _) = agent_listing(dir.path(), &model, four_items()).await;
    let fs = json!({"verb": "write", "path": "/fs/files/a.md"});
    let reqs = json!([items(&["1"]), fs]);
    let first = asked(&gate(&agent, "t1", reqs.clone()).await);
    let cards = pending(&agent);
    assert_eq!(cards.len(), 2);
    let picker = cards.iter().find(|c| c.picker.is_some()).unwrap();
    let other = cards.iter().find(|c| c.picker.is_none()).unwrap();
    assert_eq!(first, picker.id);
    answer_picked(&agent, &picker.id, GrantScope::Always, &["1"])
        .await
        .unwrap();
    let next = asked(&gate(&agent, "t1", reqs.clone()).await);
    assert_eq!(next, other.id);
    let paths: Vec<String> = agent
        .grants()
        .list()
        .unwrap()
        .iter()
        .map(|g| g.path.to_string())
        .collect();
    assert_eq!(paths, ["/device/test-items/1"]);
    agent
        .approvals()
        .answer(&other.id, ApprovalAnswer::Allow(GrantScope::Once))
        .await
        .unwrap();
    assert_eq!(gate(&agent, "t1", reqs).await["verdict"], "allow");
    close(agent).await;
}

/// P19, H30: refusals on a choices source add no `CapabilityRequired` notice; the picker is
/// the only way to grant them.
#[tokio::test]
async fn no_notice_for_choices_source() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let (agent, device) = agent_listing(dir.path(), &model, four_items()).await;
    for args in [
        items(&["1"])["args"].clone(),
        entry("2", "3")["args"].clone(),
    ] {
        let err = read(&agent, None, args).await.unwrap_err();
        assert!(
            matches!(err, DeviceError::CapabilityRequired { .. }),
            "{err:?}"
        );
    }
    assert!(agent
        .notices()
        .unwrap()
        .iter()
        .all(|n| n.kind != NoticeKind::CapabilityRequired));
    assert!(calls(&device).is_empty(), "no list without a card to show");
    close(agent).await;
}

/// The answer's audit row counts the picked items.
#[tokio::test]
async fn audit_picked_count() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let (agent, _) = agent_listing(dir.path(), &model, four_items()).await;
    let id = asked(&gate(&agent, "t1", json!([items(&["1", "2"])])).await);
    answer_picked(&agent, &id, GrantScope::Always, &["2"])
        .await
        .unwrap();
    let row = agent
        .debug_audit_tail(100)
        .into_iter()
        .find(|r| r.kind == "ApprovalAnswered")
        .unwrap();
    assert_eq!(row.detail["picked"], json!(1));
    assert_eq!(row.detail["decision"], "allow");
    // The choices call itself is neither rate-counted nor audited (H19).
    assert!(agent
        .debug_audit_tail(100)
        .iter()
        .all(|r| r.kind != "DeviceRead"));
    close(agent).await;
}

/// `list` asking for the picker (`askArg`, P7).
fn ask_list(ask: bool) -> Value {
    json!({"verb": "read", "path": SOURCE, "args": {"op": "list", "ask": ask}})
}

/// The ids of a `list` result's entries, and its `notAllowed`.
fn listed(out: &Value) -> (Vec<String>, Value) {
    let ids = out["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["id"].as_str().unwrap().to_owned())
        .collect();
    (ids, out["notAllowed"].clone())
}

fn ids(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

/// P7, H11: `list {ask: true}` asks on the picker though item 1 is covered: 1 beside the
/// schema, 2–4 in it, the preselected uncovered ones (2, 3) ticked. A pick of 3 mints its
/// grant, and the call runs once on the covered items, 1 and 3.
#[tokio::test]
async fn ask_user_opens_picker() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let (agent, _) = agent_listing(dir.path(), &model, four_items()).await;
    allow_item(&agent, "1", GrantScope::OneHour);
    let id = asked(&gate(&agent, "t1", json!([ask_list(true)])).await);
    let card = one_card(&agent).await;
    let covered: Vec<String> = card
        .picker
        .as_ref()
        .unwrap()
        .covered
        .iter()
        .map(|c| c.id.clone())
        .collect();
    assert_eq!(covered, ids(&["1"]));
    let (shown, default, _) = options(&card);
    assert_eq!(
        shown,
        opts(&[
            ("2", "Beta · Work"),
            ("3", "Gamma · Home"),
            ("4", "Delta · Home")
        ])
    );
    assert_eq!(default, json!(["2", "3"]));
    answer_picked(&agent, &id, GrantScope::Always, &["3"])
        .await
        .unwrap();
    let paths: Vec<String> = item_grants(&agent)
        .iter()
        .map(|g| g.path.to_string())
        .collect();
    assert_eq!(
        paths,
        ids(&["/device/test-items/1", "/device/test-items/3"])
    );
    let v = gate(&agent, "t1", json!([ask_list(true)])).await;
    assert_eq!(v["verdict"], "allow", "{v}");
    let lease = v["lease"].as_str().unwrap();
    let out = read(&agent, Some(lease), ask_list(true)["args"].clone())
        .await
        .unwrap();
    assert_eq!(listed(&out), (ids(&["1", "3"]), json!(2)));
    assert!(pending(&agent).is_empty());
    close(agent).await;
}

/// Review Focus 5: every listed item covered, `list {ask: true}` runs with no card at the gate
/// and at the host call, on all four.
#[tokio::test]
async fn ask_user_all_covered_runs() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let (agent, _) = agent_listing(dir.path(), &model, four_items()).await;
    for id in ["1", "2", "3", "4"] {
        allow_item(&agent, id, GrantScope::Always);
    }
    let v = gate(&agent, "t1", json!([ask_list(true)])).await;
    assert_eq!(v["verdict"], "allow", "{v}");
    let lease = v["lease"].as_str().unwrap();
    let out = read(&agent, Some(lease), ask_list(true)["args"].clone())
        .await
        .unwrap();
    assert_eq!(listed(&out), (ids(&["1", "2", "3", "4"]), json!(0)));
    assert!(pending(&agent).is_empty());
    close(agent).await;
}

/// A Deny of the picker `list {ask: true}` opened fails the call `capability_denied` instead of
/// returning what was allowed; item 1's grant is unchanged.
#[tokio::test]
async fn ask_user_deny() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let (agent, device) = agent_listing(dir.path(), &model, four_items()).await;
    allow_item(&agent, "1", GrantScope::OneHour);
    let item_one = |agent: &Agent| -> Vec<Grant> {
        item_grants(agent)
            .into_iter()
            .filter(|g| g.path.as_str() == "/device/test-items/1")
            .collect()
    };
    let before = item_one(&agent);
    assert_eq!(before.len(), 1);
    let lease = live(&agent, "t1").await;
    let answer = async {
        let card = one_card(&agent).await;
        assert!(card.picker.is_some());
        agent
            .approvals()
            .answer(&card.id, ApprovalAnswer::Deny(GrantScope::Always))
            .await
            .unwrap();
    };
    let (res, ()) = tokio::join!(
        within(
            "the read",
            read(&agent, Some(&lease), ask_list(true)["args"].clone())
        ),
        answer
    );
    assert_eq!(
        res.unwrap_err(),
        DeviceError::CapabilityDenied {
            verb: "read".into(),
            path: SOURCE.into()
        }
    );
    // Item 1's grant is unchanged; the Deny is a deny lease of this call only (H20).
    assert_eq!(item_one(&agent), before);
    assert!(calls(&device).iter().all(|(_, args)| args == &json!({})));
    assert_eq!(calls(&device).len(), 1, "only the choices call");
    close(agent).await;
}

/// P8: `ask` never reaches Kotlin; every `list` call it saw had no arguments.
#[tokio::test]
async fn ask_user_not_passed_to_kotlin() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let (agent, device) = agent_listing(dir.path(), &model, four_items()).await;
    allow_item(&agent, "1", GrantScope::Always);
    let id = asked(&gate(&agent, "t1", json!([ask_list(true)])).await);
    answer_picked(&agent, &id, GrantScope::Always, &["2"])
        .await
        .unwrap();
    let v = gate(&agent, "t1", json!([ask_list(true)])).await;
    let lease = v["lease"].as_str().unwrap();
    let out = read(&agent, Some(lease), ask_list(true)["args"].clone())
        .await
        .unwrap();
    assert_eq!(listed(&out), (ids(&["1", "2"]), json!(2)));
    let seen = calls(&device);
    assert_eq!(seen.len(), 2, "the choices call and the read: {seen:?}");
    assert!(
        seen.iter().all(|c| c == &("list".to_string(), json!({}))),
        "{seen:?}"
    );
    close(agent).await;
}

/// `list {ask: false}` is a directory read (B19): with item 1 covered it runs with no card.
#[tokio::test]
async fn ask_false_is_directory_read() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let (agent, device) = agent_listing(dir.path(), &model, four_items()).await;
    allow_item(&agent, "1", GrantScope::Always);
    let v = gate(&agent, "t1", json!([ask_list(false)])).await;
    assert_eq!(v["verdict"], "allow", "{v}");
    let lease = v["lease"].as_str().unwrap();
    let out = read(&agent, Some(lease), ask_list(false)["args"].clone())
        .await
        .unwrap();
    assert_eq!(listed(&out), (ids(&["1"]), json!(3)));
    assert!(pending(&agent).is_empty());
    assert_eq!(calls(&device), vec![("list".to_string(), json!({}))]);
    close(agent).await;
}

/// An undeclaring tool's host call with `ask: true` files the same picker card through
/// `ask_with_choices`, and runs on the covered items once answered.
#[tokio::test]
async fn ask_user_host_call_without_gate() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let (agent, _) = agent_listing(dir.path(), &model, four_items()).await;
    allow_item(&agent, "1", GrantScope::Always);
    let lease = live(&agent, "t1").await;
    let answer = async {
        let card = one_card(&agent).await;
        assert_eq!(card.task_id, "t1");
        let picker = card.picker.as_ref().unwrap();
        assert_eq!(picker.covered.len(), 1);
        let (shown, default, _) = options(&card);
        assert_eq!(shown.len(), 3);
        assert_eq!(default, json!(["2", "3"]));
        answer_picked(&agent, &card.id, GrantScope::OneHour, &["4"])
            .await
            .unwrap();
    };
    let (res, ()) = tokio::join!(
        within(
            "the read",
            read(&agent, Some(&lease), ask_list(true)["args"].clone())
        ),
        answer
    );
    assert_eq!(listed(&res.unwrap()), (ids(&["1", "4"]), json!(2)));
    close(agent).await;
}
