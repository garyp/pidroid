//! The generic device flow on a read source (Phase 6a Task 4; design "Host functions" steps
//! 1–8 without lists, "The result contract", "Android runtime permissions (shared)"): the test
//! source `/device/test-items`, compiled only with test hooks, run through
//! `DeviceHost::run_for_test` (P8: `device_call` refuses read ops). A Settings grant
//! `read /device/test-items/2` covers item 2's entries.

use crate::common;

use common::{gate, spec, test_config, within};

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use pidroid_core::agent::{Agent, AgentConfig, AgentError};
use pidroid_core::broker::capability::Mode;
use pidroid_core::broker::path::{self, Verb};
use pidroid_core::broker::{GrantScope, ManualClock};
use pidroid_core::device::result::DeviceError;
use pidroid_core::device::RecordingDevice;
use pidroid_core::policy::NoticeKind;
use pidroid_core::runtime::Message;
use serde_json::{json, Value};
use test_support::ScriptedServer;

/// 2026-11-27 12:00 UTC.
const NOON: u64 = 1_795_780_800_000;
const SOURCE: &str = "/device/test-items";

fn entry(item: &str) -> Value {
    json!({"op": "entry", "item": item, "entry": "7"})
}

/// A config whose device answers `/device/test-items` with `reply`, on a manual clock.
fn config(
    dir: &Path,
    model: &ScriptedServer,
    reply: impl Fn(&str, &Value) -> String + Send + Sync + 'static,
) -> (AgentConfig, Arc<RecordingDevice>, Arc<ManualClock>) {
    let device = Arc::new(RecordingDevice::default().with_source(SOURCE, reply));
    let clock = Arc::new(ManualClock::new(NOON));
    let mut cfg = test_config(dir, &model.origin());
    cfg.device = Some(device.clone());
    cfg.clock = clock.clone();
    (cfg, device, clock)
}

fn entry_reply(_op: &str, _args: &Value) -> String {
    r#"{"item":"2","id":"7","text":"hello"}"#.into()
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

/// The agent, with the Settings grant `read /device/test-items/2` (prefix, Always).
async fn granted(cfg: AgentConfig) -> Agent {
    let agent = start(cfg).await;
    agent
        .grants()
        .set(spec(
            Verb::Read,
            path::parse("/device/test-items/2").unwrap(),
            Mode::Allow,
            GrantScope::Always,
        ))
        .unwrap();
    agent
}

/// A read through the generic flow, for tool call lease token `call`.
async fn read(agent: &Agent, call: Option<&str>, args: Value) -> Result<Value, DeviceError> {
    agent
        .debug_device_host()
        .await
        .run_for_test(Verb::Read, call, SOURCE, args)
        .await
}

fn calls(device: &RecordingDevice) -> Vec<(String, String, Value)> {
    device.calls.lock().unwrap().clone()
}

fn notices(agent: &Agent, kind: NoticeKind) -> Vec<Value> {
    agent
        .notices()
        .unwrap()
        .into_iter()
        .filter(|n| n.kind == kind)
        .map(|n| n.detail)
        .collect()
}

/// The `DeviceRead` audit rows, oldest first.
fn device_reads(agent: &Agent) -> Vec<(Option<String>, Value)> {
    let mut rows: Vec<_> = agent
        .debug_audit_tail(1000)
        .into_iter()
        .filter(|r| r.kind == "DeviceRead")
        .map(|r| (r.ext, r.detail))
        .collect();
    rows.reverse();
    rows
}

/// Kotlin sees the op and the validated arguments, nothing else, and the value comes back
/// checked.
#[tokio::test]
async fn entry_runs_under_item_grant() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let (cfg, device, _) = config(dir.path(), &model, entry_reply);
    let agent = granted(cfg).await;
    let out = read(&agent, None, entry("2")).await.unwrap();
    assert_eq!(out, json!({"item": "2", "id": "7", "text": "hello"}));
    assert_eq!(
        calls(&device),
        vec![(
            SOURCE.to_string(),
            "entry".to_string(),
            json!({"item": "2", "entry": "7"})
        )]
    );
    assert!(agent.approvals().pending().unwrap().is_empty());
    within("close", agent.close()).await.unwrap();
}

/// An uncovered request on a choices source never gets a plain card (H30, Task 7): with no
/// live call it fails `capability_required` with no card, no notice and no Kotlin call; with
/// one, Rust lists the items and asks on a picker card (here denied, so `capability_denied`).
#[tokio::test]
async fn uncovered_item_needs_picker() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let (cfg, device, _) = config(dir.path(), &model, |op, args| match op {
        "list" => r#"{"items":[{"id":"3","name":"Three","visible":true}]}"#.into(),
        _ => entry_reply(op, args),
    });
    let agent = granted(cfg).await;
    let err = read(&agent, None, entry("3")).await.unwrap_err();
    assert_eq!(
        err,
        DeviceError::CapabilityRequired {
            verb: "read".into(),
            path: "/device/test-items/3/entries/7".into()
        }
    );
    assert!(agent.approvals().pending().unwrap().is_empty());
    assert!(notices(&agent, NoticeKind::CapabilityRequired).is_empty());
    assert!(calls(&device).is_empty());
    let live = gate(&agent, "t1", json!([])).await;
    let lease = live["lease"].as_str().unwrap().to_owned();
    let deny = async {
        let card = within("the picker card", async {
            loop {
                if let Some(c) = agent.approvals().pending().unwrap().pop() {
                    return c;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await;
        assert!(card.picker.is_some(), "{card:?}");
        agent
            .approvals()
            .answer(
                &card.id,
                pidroid_core::broker::ApprovalAnswer::Deny(GrantScope::Once),
            )
            .await
            .unwrap();
    };
    let (res, ()) = tokio::join!(read(&agent, Some(&lease), entry("3")), deny);
    assert_eq!(
        res.unwrap_err(),
        DeviceError::CapabilityDenied {
            verb: "read".into(),
            path: "/device/test-items/3/entries/7".into()
        }
    );
    assert_eq!(calls(&device).len(), 1, "the list only");
    within("close", agent.close()).await.unwrap();
}

/// Android's permission is off: `permission_off` naming the declared permission, one
/// `DevicePermissionOff` notice a local day for two calls, and no card.
#[tokio::test]
async fn permission_off_no_card() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let (cfg, device, _) = config(dir.path(), &model, |_, _| {
        r#"{"error":"permission"}"#.into()
    });
    let agent = granted(cfg).await;
    for _ in 0..2 {
        let err = read(&agent, None, entry("2")).await.unwrap_err();
        assert_eq!(
            err,
            DeviceError::PermissionOff {
                source: SOURCE.into(),
                permission: "app.pidroid.permission.TEST_ITEMS".into()
            }
        );
        assert_eq!(
            err.to_host_error(),
            r#"DeviceError {"code":"permission_off","source":"/device/test-items","permission":"app.pidroid.permission.TEST_ITEMS"}"#
        );
    }
    assert_eq!(
        notices(&agent, NoticeKind::DevicePermissionOff),
        vec![json!({"source": SOURCE})]
    );
    assert!(agent.approvals().pending().unwrap().is_empty());
    assert_eq!(calls(&device).len(), 2);
    within("close", agent.close()).await.unwrap();
}

/// Values "Rate": the test source allows 3 an hour; its window is its own, so notify's is
/// untouched.
#[tokio::test]
async fn rate_per_source() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let (cfg, device, clock) = config(dir.path(), &model, entry_reply);
    let agent = granted(cfg).await;
    for _ in 0..3 {
        read(&agent, None, entry("2")).await.unwrap();
        clock.advance_ms(1_000);
    }
    let err = read(&agent, None, entry("2")).await.unwrap_err();
    assert_eq!(
        err,
        DeviceError::RateLimited {
            source: SOURCE.into(),
            retry_after_ms: 3_600_000 - 3_000
        }
    );
    assert_eq!(calls(&device).len(), 3);
    let notify = json!({"ext": "device", "path": "/device/notify", "args": {"op": "post", "title": "t", "text": "x"}});
    agent
        .debug_host_call("device_call", Message::json(notify.to_string()))
        .await
        .unwrap();
    assert_eq!(calls(&device).len(), 4);
    within("close", agent.close()).await.unwrap();
}

/// Design "Audit": one `DeviceRead` per Kotlin call of a read op, with counts only.
#[tokio::test]
async fn device_read_audited() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let (cfg, device, _) = config(dir.path(), &model, entry_reply);
    let agent = granted(cfg).await;
    read(&agent, None, entry("2")).await.unwrap();
    read(
        &agent,
        None,
        json!({"op": "entry", "item": "2", "entry": "8"}),
    )
    .await
    .unwrap();
    // Refused before Kotlin: no row.
    read(&agent, None, entry("3")).await.unwrap_err();
    let row = json!({
        "source": SOURCE, "op": "entry", "items": 1, "rows": 0, "truncated": false,
        "conversation": null, "thread": null,
    });
    assert_eq!(device_reads(&agent), vec![(None, row.clone()), (None, row)]);
    assert_eq!(calls(&device).len(), 2);
    within("close", agent.close()).await.unwrap();
}

/// Final review M2: a read of a live tool call names its conversation and thread on the
/// `DeviceRead` row; a read of no call names neither.
#[tokio::test]
async fn device_read_audit_carries_thread() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let (cfg, _, _) = config(dir.path(), &model, entry_reply);
    let agent = granted(cfg).await;
    let args = json!({"taskId": "t1", "tool": "write", "conversationId": "8", "threadId": "5",
                      "requests": []});
    let out = agent
        .debug_host_call("broker_check", Message::json(args.to_string()))
        .await
        .unwrap();
    let v: Value = serde_json::from_str(&out.json).unwrap();
    assert_eq!(v["verdict"], "allow", "{v}");
    let token = v["lease"].as_str().unwrap().to_owned();
    read(&agent, Some(&token), entry("2")).await.unwrap();
    read(&agent, None, entry("2")).await.unwrap();
    let rows: Vec<(Value, Value)> = device_reads(&agent)
        .into_iter()
        .map(|(_, d)| (d["conversation"].clone(), d["thread"].clone()))
        .collect();
    assert_eq!(
        rows,
        vec![(json!("8"), json!("5")), (Value::Null, Value::Null)]
    );
    within("close", agent.close()).await.unwrap();
}

/// The result contract end to end: an excluded column is dropped and an extra property kept;
/// a reply the schema refuses is `device_error`.
#[tokio::test]
async fn reply_checked_end_to_end() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let (cfg, _, _) = config(dir.path(), &model, |_, args| {
        if args["entry"] == "7" {
            r#"{"item":"2","id":"7","text":"t","secret":"s","sync_x":1,"pidroid.app:secret":2,"extra":{"k":1}}"#
                .into()
        } else {
            r#"{"item":"2","id":"8"}"#.into()
        }
    });
    let agent = granted(cfg).await;
    let out = read(&agent, None, entry("2")).await.unwrap();
    assert_eq!(
        out,
        json!({"item": "2", "id": "7", "text": "t", "extra": {"k": 1}})
    );
    let err = read(
        &agent,
        None,
        json!({"op": "entry", "item": "2", "entry": "8"}),
    )
    .await
    .unwrap_err();
    let DeviceError::DeviceError { detail } = &err else {
        panic!("{err:?}");
    };
    assert!(detail.contains("test-items/entry.json"), "{detail}");
    within("close", agent.close()).await.unwrap();
}
