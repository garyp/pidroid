//! Plan 2a Task 7: installed extensions load after boot and before resume, through the module
//! loader (`ext::loader`): the import map's virtual modules are the bundle's own instances,
//! `pidroid:*` instances carry the name Rust read from the verified manifest, imports out of an
//! extension are refused, and a load that fails, hangs or allocates without bound turns that
//! version off with an `ExtensionFailed` notice instead of looping.

use crate::common;

use common::{script, tool_results, within};

use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::sync::Arc;
use std::time::Duration;

use common::{inline, install, test_config, tool_details};
use pidroid_core::agent::{Agent, AgentConfig, AgentError, SubmitOutcome};
use pidroid_core::broker::card::card_details;
use pidroid_core::broker::{ApprovalAnswer, GrantScope};
use pidroid_core::convert::{ChildRunner, ConvertError, Converter, Op};
use pidroid_core::datadir::DataDir;
use pidroid_core::device::RecordingDevice;
use pidroid_core::ext::{read_draft, ExtensionVersion, Snapshot};
use pidroid_core::policy::{NoticeKind, PolicyStore};
use pidroid_core::runtime::Message;
use serde_json::{json, Value};
use test_support::ScriptedServer;

const HELLO: &str = include_str!("fixtures/anthropic_hello.sse");
const TOO_MUCH: &str = "it used too much time or memory while loading";

fn fixture(name: &str) -> Snapshot {
    read_draft(
        &Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/ext")
            .join(name),
    )
    .unwrap()
}

/// An example PiDroid ships under `/resources/examples/extensions` (plan 2a P19: one copy of its files).
fn shipped_example(name: &str) -> Snapshot {
    read_draft(
        &Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../runtime-js/agent-docs/examples/extensions")
            .join(name),
    )
    .unwrap()
}

/// An extension `name` whose entry defines one tool, `tool`, after `prelude` runs.
fn with_tool(name: &str, tool: &str, prelude: &str) -> Snapshot {
    inline(
        name,
        &format!(
            r#"import {{ defineExtension, defineTool }} from "@earendil-works/pi-durable";
import {{ obj }} from "@earendil-works/pi-schema";
{prelude}
export const E = defineExtension({{
  name: "{name}",
  tools: [defineTool({{ name: "{tool}", description: "x", parameters: obj({{}}), execute: async () => ({{ output: [] }}) }})],
}});
"#
        ),
    )
}

/// One Anthropic SSE answer that calls `tool` with `input`.
fn tool_call_sse(tool: &str, input: &Value) -> String {
    let ev = |t: &str, d: Value| format!("event: {t}\ndata: {d}\n\n");
    [
        ev(
            "message_start",
            json!({"type":"message_start","message":{"id":"msg_0","type":"message","role":"assistant","model":"claude-haiku-5-5","content":[],"stop_reason":null,"stop_sequence":null,"usage":{"input_tokens":10,"output_tokens":0}}}),
        ),
        ev(
            "content_block_start",
            json!({"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":"toolu_1","name":tool,"input":{}}}),
        ),
        ev(
            "content_block_delta",
            json!({"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":input.to_string()}}),
        ),
        ev("content_block_stop", json!({"type":"content_block_stop","index":0})),
        ev(
            "message_delta",
            json!({"type":"message_delta","delta":{"stop_reason":"tool_use","stop_sequence":null},"usage":{"output_tokens":12}}),
        ),
        ev("message_stop", json!({"type":"message_stop"})),
    ]
    .concat()
}

/// The model server: each of `calls` (a tool name and its input, or `None` for a plain answer)
/// answered by the hello fixture.
async fn model(calls: &[Option<(&str, Value)>]) -> ScriptedServer {
    let scripts = calls
        .iter()
        .flat_map(|c| match c {
            Some((tool, input)) => vec![script(&tool_call_sse(tool, input)), script(HELLO)],
            None => vec![script(HELLO)],
        })
        .collect();
    ScriptedServer::start(vec![("/v1/messages", scripts)]).await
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

fn version(agent: &Agent, name: &str) -> ExtensionVersion {
    agent
        .extensions()
        .all_versions()
        .unwrap()
        .into_iter()
        .find(|v| v.name == name)
        .unwrap_or_else(|| panic!("{name} is not installed"))
}

/// The `ExtensionFailed` notices: `(name, reason)`.
fn failed_notices(agent: &Agent) -> Vec<(String, String)> {
    agent
        .notices()
        .unwrap()
        .into_iter()
        .filter(|n| n.kind == NoticeKind::ExtensionFailed)
        .map(|n| {
            (
                n.detail["name"].as_str().unwrap_or_default().to_string(),
                n.detail["reason"].as_str().unwrap_or_default().to_string(),
            )
        })
        .collect()
}

/// Asserts `name` is off with `reason` as its load error and in an `ExtensionFailed` notice.
fn assert_turned_off(agent: &Agent, name: &str, reason: &str) {
    let v = version(agent, name);
    assert!(!v.active, "{name} is still active");
    let err = v.load_error.unwrap_or_default();
    assert!(
        err.contains(reason),
        "{name}: load error {err:?} lacks {reason:?}"
    );
    assert!(
        failed_notices(agent)
            .iter()
            .any(|(n, r)| n == name && r.contains(reason)),
        "{name}: no notice with {reason:?}: {:?}",
        failed_notices(agent)
    );
}

#[tokio::test]
async fn greeter_tool_runs() {
    let dir = tempfile::tempdir().unwrap();
    install(dir.path(), &[fixture("greeter")]);
    let model = model(&[Some((
        "greet",
        json!({"name": "Ada", "path": "/workspace/hello.txt"}),
    ))])
    .await;
    let agent = start(test_config(dir.path(), &model.origin())).await;
    let installed = agent.debug_extensions().await.unwrap();
    let names: Vec<&String> = installed.keys().collect();
    assert_eq!(installed["greeter"], vec!["greet".to_string()]);
    assert!(names.contains(&&"stamp".to_string()), "{names:?}");

    let outcome = within("submit", agent.submit("greet Ada", "r1", None))
        .await
        .unwrap();
    assert_eq!(outcome, SubmitOutcome::Answered);
    assert_eq!(tool_results(&agent).await.last().unwrap(), "Hello, Ada!");
    assert_eq!(
        std::fs::read_to_string(dir.path().join("vfs/workspace/hello.txt")).unwrap(),
        "Hello, Ada!"
    );
    let details = tool_details(&agent).await;
    assert_eq!(
        details.last().unwrap()["_pidroid"],
        json!({"ext": "greeter", "ver": "1.0.0"})
    );

    // Booted paused, then unpaused once the extensions were in (fix round 1, ruling 3).
    assert!(!agent.debug_runtime_paused().await.unwrap());

    // A runtime restart loads it again (P11).
    agent.debug_poison_runtime().await.unwrap();
    assert!(agent
        .debug_extensions()
        .await
        .unwrap()
        .contains_key("greeter"));
    assert!(version(&agent, "greeter").active);
    assert!(failed_notices(&agent).is_empty());
    within("close", agent.close()).await.unwrap();
}

#[tokio::test]
async fn virtual_modules_are_the_bundle_instances() {
    let dir = tempfile::tempdir().unwrap();
    install(dir.path(), &[fixture("greeter"), fixture("probe-ident")]);
    let model = model(&[Some((
        "greet",
        json!({"name": "Ada", "path": "/workspace/hello.txt"}),
    ))])
    .await;
    let agent = start(test_config(dir.path(), &model.origin())).await;
    let outcome = within("submit", agent.submit("greet Ada", "r1", None))
        .await
        .unwrap();
    assert_eq!(outcome, SubmitOutcome::Answered);
    let last = tool_results(&agent).await.pop().unwrap();
    assert!(last.contains("blocked by probe"), "{last}");
    assert!(!dir.path().join("vfs/workspace/hello.txt").exists());
    within("close", agent.close()).await.unwrap();
}

/// `node:path` is the one Node module an installed extension may import, by name or as its default.
#[tokio::test]
async fn an_extension_imports_node_path() {
    let dir = tempfile::tempdir().unwrap();
    let snap = inline(
        "paths",
        r#"import { defineExtension, defineTool } from "@earendil-works/pi-durable";
import { obj } from "@earendil-works/pi-schema";
import path, { posix } from "node:path";
export const E = defineExtension({
  name: "paths",
  tools: [defineTool({ name: "where", description: "x", parameters: obj({}),
    execute: async () => ({ output: [{ type: "text", text: posix.resolve("/files", "a/../b") + " " + path.join("c", "d") }] }) })],
});
"#,
    );
    install(dir.path(), &[snap]);
    let model = model(&[Some(("where", json!({})))]).await;
    let agent = start(test_config(dir.path(), &model.origin())).await;
    let outcome = within("submit", agent.submit("where", "r1", None))
        .await
        .unwrap();
    assert_eq!(outcome, SubmitOutcome::Answered);
    assert_eq!(tool_results(&agent).await.pop().unwrap(), "/files/b c/d");
    within("close", agent.close()).await.unwrap();
}

#[tokio::test]
async fn pidroid_instance_carries_the_rust_name() {
    let dir = tempfile::tempdir().unwrap();
    install(dir.path(), &[fixture("notifier")]);
    let model = model(&[Some(("notify_user", json!({"text": "tea"})))]).await;
    let device = Arc::new(RecordingDevice::default());
    let mut cfg = test_config(dir.path(), &model.origin());
    cfg.device = Some(device.clone());
    let agent = start(cfg).await;
    // `open` asks on the call's card (plan 2c Task 4) and waits, so the turn parks (Task 6); the
    // user denies it.
    let outcome = within("submit", agent.submit("remind me", "r1", None)).await;
    assert_eq!(outcome.unwrap(), SubmitOutcome::Parked);
    let card = agent
        .approvals()
        .pending()
        .unwrap()
        .pop()
        .expect("the open card");
    assert_eq!(card.tool, "notify_user");
    agent
        .approvals()
        .answer(&card.id, ApprovalAnswer::Deny(GrantScope::Once))
        .await
        .unwrap();
    within("resume", agent.resume()).await.unwrap();
    assert_eq!(
        tool_results(&agent).await.last().unwrap(),
        "notified (activity), open: capability_denied"
    );
    assert_eq!(device.calls.lock().unwrap().len(), 1);

    // A name Rust did not load is refused, whatever the runtime sends.
    let err = agent
        .debug_host_call(
            "surface_update",
            Message::json(
                json!({"ext": "ghost", "surfaceId": "s", "path": "/t", "value": 1}).to_string(),
            ),
        )
        .await
        .unwrap_err();
    assert!(err.starts_with("BadHandle: unknown extension"), "{err}");
    // A device call fails only with its typed error (P29).
    for args in [
        json!({"ext": "ghost", "path": "/device/notify", "args": {"op": "post", "title": "t", "text": "x"}}),
        json!({"path": "/device/notify", "args": {"op": "post", "title": "t", "text": "x"}}),
    ] {
        let err = agent
            .debug_host_call("device_call", Message::json(args.to_string()))
            .await
            .unwrap_err();
        assert_eq!(
            err,
            r#"DeviceError {"code":"invalid_args","arg":"ext","rule":"unknown"}"#
        );
    }
    assert_eq!(device.calls.lock().unwrap().len(), 1);
    within("close", agent.close()).await.unwrap();

    let data = Arc::new(DataDir::open(dir.path().to_path_buf()).unwrap());
    let policy = PolicyStore::in_data_dir(data).unwrap();
    let rows = policy.audit_tail(200).unwrap();
    // The denied `open` is audited under the name Rust bound the instance to.
    let refused: Vec<_> = rows
        .iter()
        .filter(|r| r.kind == "CapabilityDenied")
        .collect();
    assert_eq!(refused.len(), 1, "{rows:?}");
    assert_eq!(refused[0].ext.as_deref(), Some("notifier"), "{rows:?}");
}

#[tokio::test]
async fn resolver_refuses_escapes_and_unknown_imports() {
    let dir = tempfile::tempdir().unwrap();
    let bad = [
        ("bad-escape", "../../greeter/1.0.0/index.ts"),
        ("bad-agent", "agent"),
        ("bad-instance", "pidroid:device@greeter"),
        ("bad-node", "fs"),
        ("bad-package", "left-pad"),
        ("bad-debug", "pidroid-debug-host"),
        ("bad-climb", "../pidroid-debug-eval-0"),
    ];
    let mut snaps = vec![fixture("greeter")];
    snaps.extend(bad.iter().map(|(name, import)| {
        with_tool(
            name,
            "t",
            &format!("import * as x from \"{import}\";\nexport const X = x;"),
        )
    }));
    install(dir.path(), &snaps);
    let model = ScriptedServer::start(vec![]).await;
    let agent = start(test_config(dir.path(), &model.origin())).await;
    for (name, import) in bad {
        assert_turned_off(&agent, name, "it failed to load: ");
        let err = version(&agent, name).load_error.unwrap();
        assert!(err.contains(import), "{name}: {err}");
    }
    assert_turned_off(
        &agent,
        "bad-escape",
        "import ../../greeter/1.0.0/index.ts escapes the extension",
    );
    assert_turned_off(
        &agent,
        "bad-package",
        "unknown import left-pad (available: @a2ui/agent, @earendil-works/chord/context",
    );
    let installed = agent.debug_extensions().await.unwrap();
    assert!(installed.contains_key("greeter"));
    assert!(
        bad.iter().all(|(n, _)| !installed.contains_key(*n)),
        "{installed:?}"
    );
    assert!(version(&agent, "greeter").active);
    assert_eq!(agent.debug_boots(), 1);
    within("close", agent.close()).await.unwrap();
}

#[tokio::test]
async fn tool_name_collision_refused() {
    let dir = tempfile::tempdir().unwrap();
    install(dir.path(), &[with_tool("collider", "write", "")]);
    let model = model(&[Some((
        "write",
        json!({"path": "/workspace/w.txt", "content": "built-in"}),
    ))])
    .await;
    let agent = start(test_config(dir.path(), &model.origin())).await;
    assert_turned_off(
        &agent,
        "collider",
        "it failed to load: PiDroid has its own write tool. Ask the assistant to rename this \
         extension's tool and install it again.",
    );
    let outcome = within("submit", agent.submit("write it", "r1", None))
        .await
        .unwrap();
    assert_eq!(outcome, SubmitOutcome::Answered);
    assert_eq!(
        std::fs::read_to_string(dir.path().join("vfs/workspace/w.txt")).unwrap(),
        "built-in"
    );
    assert_eq!(
        tool_details(&agent).await.last().unwrap()["_pidroid"],
        json!({"ext": "fs-tools", "ver": "1.0.0"})
    );
    within("close", agent.close()).await.unwrap();
}

/// An extension installed before PiDroid had a tool of the same name is turned off at the next
/// start, with a notice saying what to do; it stays installed.
#[tokio::test]
async fn an_extension_with_a_file_tool_name_is_turned_off_and_kept() {
    let dir = tempfile::tempdir().unwrap();
    install(dir.path(), &[with_tool("notes", "delete", "")]);
    let model = model(&[]).await;
    let agent = start(test_config(dir.path(), &model.origin())).await;
    assert_turned_off(
        &agent,
        "notes",
        "PiDroid has its own delete tool. Ask the assistant to rename this extension's tool \
         and install it again.",
    );
    assert_eq!(version(&agent, "notes").version, "1.0.0");
    within("close", agent.close()).await.unwrap();
}

/// An extension that looks for a tool by the name it had in PiDroid 2.2.0 keeps running and the
/// user is told, once, that the check no longer matches.
#[tokio::test]
async fn an_extension_naming_a_renamed_tool_is_named_in_a_notice() {
    let dir = tempfile::tempdir().unwrap();
    install(
        dir.path(),
        &[with_tool(
            "guard",
            "check",
            r#"export const GUARDED = ["delete_file"];"#,
        )],
    );
    let model = model(&[]).await;
    let cfg = test_config(dir.path(), &model.origin());
    let reason = "guard mentions delete_file, which is now delete. Anything in it that looks \
                  for the old name no longer matches. Ask the assistant to update it.";
    for _ in 0..2 {
        let agent = start(cfg.clone()).await;
        let v = version(&agent, "guard");
        assert!(v.active);
        assert_eq!(v.load_error.as_deref(), Some(reason));
        assert_eq!(failed_notices(&agent), [("guard".into(), reason.into())]);
        let notice = agent.notices().unwrap().pop().unwrap();
        assert_eq!(notice.detail["outdated"], true, "nothing of it was stopped");
        within("close", agent.close()).await.unwrap();
    }
}

/// Review Focus 2: `prelude` trips the runtime at load. The start restarts the runtime once
/// and turns the version off; other extensions and conversations work, and the next start
/// does not restart.
async fn tripping_load_is_turned_off(prelude: &str) {
    let dir = tempfile::tempdir().unwrap();
    install(
        dir.path(),
        &[fixture("greeter"), with_tool("bomb", "boom", prelude)],
    );
    let model = model(&[None, None]).await;
    let cfg = test_config(dir.path(), &model.origin());
    let agent = start(cfg.clone()).await;
    assert_eq!(agent.debug_boots(), 2, "one runtime restart");
    assert_turned_off(&agent, "bomb", TOO_MUCH);
    assert!(version(&agent, "greeter").active);
    assert!(agent
        .debug_extensions()
        .await
        .unwrap()
        .contains_key("greeter"));
    let outcome = within("submit", agent.submit("hello", "r1", None))
        .await
        .unwrap();
    assert_eq!(outcome, SubmitOutcome::Answered);
    within("close", agent.close()).await.unwrap();

    let agent = start(cfg).await;
    assert_eq!(agent.debug_boots(), 1, "no restart on the next start");
    assert!(!version(&agent, "bomb").active);
    let outcome = within("submit", agent.submit("hello again", "r2", None))
        .await
        .unwrap();
    assert_eq!(outcome, SubmitOutcome::Answered);
    within("close", agent.close()).await.unwrap();
}

/// Fix round 1, ruling 1: a timer one extension set at load spins while later ones load. The
/// trip names the timer's extension (from the stack), not the one loading.
#[tokio::test]
async fn load_trip_blames_the_extension_on_the_stack() {
    let dir = tempfile::tempdir().unwrap();
    install(
        dir.path(),
        &[
            with_tool("aaa-timer", "a", "setTimeout(() => { for (;;) {} }, 0);"),
            with_tool(
                "bbb-innocent",
                "b",
                "await new Promise(r => setTimeout(r, 20));",
            ),
            with_tool("ccc-innocent", "c", ""),
        ],
    );
    let model = model(&[None]).await;
    let agent = start(test_config(dir.path(), &model.origin())).await;
    assert!(agent.debug_boots() <= 2, "{} boots", agent.debug_boots());
    assert_turned_off(&agent, "aaa-timer", "it used too much time or memory");
    for name in ["bbb-innocent", "ccc-innocent"] {
        assert!(version(&agent, name).active, "{name} was turned off");
        assert!(agent.debug_extensions().await.unwrap().contains_key(name));
    }
    let outcome = within("submit", agent.submit("hello", "r1", None))
        .await
        .unwrap();
    assert_eq!(outcome, SubmitOutcome::Answered);
    within("close", agent.close()).await.unwrap();
}

/// Fix round 1, ruling 2: a tool that spins after load trips the runtime; the trip names its
/// extension, which is turned off with a notice, and the next call works.
#[tokio::test]
async fn spinning_tool_is_turned_off() {
    let dir = tempfile::tempdir().unwrap();
    let spinner = inline(
        "spinner",
        r#"import { defineExtension, defineTool } from "@earendil-works/pi-durable";
import { obj } from "@earendil-works/pi-schema";
export const E = defineExtension({
  name: "spinner",
  tools: [defineTool({ name: "spin", description: "x", parameters: obj({}), execute: async () => { for (;;) {} } })],
});
"#,
    );
    install(dir.path(), &[fixture("greeter"), spinner]);
    let model = model(&[Some(("spin", json!({}))), None]).await;
    let agent = start(test_config(dir.path(), &model.origin())).await;
    assert!(version(&agent, "spinner").active);
    let res = within("submit", agent.submit("spin", "r1", None)).await;
    assert!(res.is_err(), "{res:?}");
    assert_turned_off(&agent, "spinner", "it used too much time or memory");
    assert!(version(&agent, "greeter").active);
    let installed = agent.debug_extensions().await.unwrap();
    assert!(installed.contains_key("greeter") && !installed.contains_key("spinner"));
    let id = agent.create_conversation(None).await.unwrap();
    let outcome = within("submit", agent.submit("hello", "r2", Some(&id)))
        .await
        .unwrap();
    assert_eq!(outcome, SubmitOutcome::Answered);
    within("close", agent.close()).await.unwrap();
}

/// Fix round 1, ruling 1: trips that name no extension, twice in a row in runtimes with
/// extensions loaded, make the next runtimes load none (memory only), with one notice; a
/// successful call in between resets the count, and a new start loads them again.
#[tokio::test]
async fn unattributed_trips_skip_extensions() {
    let dir = tempfile::tempdir().unwrap();
    install(dir.path(), &[fixture("greeter")]);
    let model = ScriptedServer::start(vec![]).await;
    let cfg = test_config(dir.path(), &model.origin());
    let agent = start(cfg.clone()).await;
    let has_greeter = async |agent: &Agent| {
        agent
            .debug_extensions()
            .await
            .unwrap()
            .contains_key("greeter")
    };
    // `debug_poison_runtime` spins in a module that is no extension's.
    agent.debug_poison_runtime().await.unwrap();
    assert!(
        has_greeter(&agent).await,
        "a successful call resets the count"
    );
    agent.debug_poison_runtime().await.unwrap();
    agent.debug_poison_runtime().await.unwrap();
    assert!(!has_greeter(&agent).await, "skipped after two in a row");
    assert!(version(&agent, "greeter").active, "the store is unchanged");
    let skipped: Vec<_> = agent
        .notices()
        .unwrap()
        .into_iter()
        .filter(|n| n.kind == NoticeKind::ExtensionFailed)
        .map(|n| n.detail)
        .collect();
    assert_eq!(skipped, vec![json!({"skipped": "restarts"})]);
    within("close", agent.close()).await.unwrap();
    let agent = start(cfg).await;
    assert!(has_greeter(&agent).await, "loaded again on the next start");
    within("close", agent.close()).await.unwrap();
}

/// Gives installed extension `from` the name `to` on disk and in the store, as if `to` had been
/// free when it was installed and a newer PiDroid then added a built-in of that name.
fn rename_installed(dir: &Path, from: &str, to: &str) {
    let files = dir.join("vfs/extensions");
    std::fs::rename(files.join(from), files.join(to)).unwrap();
    let n = rusqlite::Connection::open(dir.join("policy/policy.db"))
        .unwrap()
        .execute(
            "UPDATE extensions SET name = ?2, manifest_json = replace(manifest_json, ?3, ?4) \
             WHERE name = ?1",
            [
                from,
                to,
                &format!("\"name\":\"{from}\""),
                &format!("\"name\":\"{to}\""),
            ],
        )
        .unwrap();
    assert_eq!(n, 1);
}

/// A new built-in that takes an installed extension's name turns off that extension only, keeps
/// its files and says why once; it can be deleted but not turned on.
#[tokio::test]
async fn an_extension_with_a_built_in_name_is_the_only_one_left_off() {
    let dir = tempfile::tempdir().unwrap();
    install(
        dir.path(),
        &[fixture("greeter"), with_tool("notes", "note", "")],
    );
    rename_installed(dir.path(), "notes", "git");
    let model = model(&[]).await;
    let cfg = test_config(dir.path(), &model.origin());
    let reason = "PiDroid now has its own extension called git, so yours is off. Its files and \
                  data are kept. Ask the assistant to install it under another name.";
    for _ in 0..2 {
        let agent = start(cfg.clone()).await;
        let loaded = agent.debug_extensions().await.unwrap();
        assert!(loaded.contains_key("greeter"), "{loaded:?}");
        assert_turned_off(&agent, "git", reason);
        assert_eq!(failed_notices(&agent), [("git".into(), reason.into())]);
        within("close", agent.close()).await.unwrap();
    }
    assert!(dir
        .path()
        .join("vfs/extensions/git/1.0.0/index.ts")
        .is_file());
    let agent = start(cfg).await;
    let err = agent.activate("git", "1.0.0").await.unwrap_err();
    assert!(err.to_string().contains(reason), "{err}");
    agent.delete_extension("git", None).await.unwrap();
    assert!(agent
        .extensions()
        .versions()
        .unwrap()
        .iter()
        .all(|v| v.name != "git"));
    within("close", agent.close()).await.unwrap();
}

/// Fix round 1, ruling 4: an unreadable extensions table (a row that does not parse, or one
/// the start-up sweep cannot read) loads no extension, with a notice; the start succeeds.
#[tokio::test]
async fn corrupt_extensions_table_loads_none() {
    for corrupt in [
        "UPDATE extensions SET manifest_json = '{}'",
        "UPDATE extensions SET version = X'00ff'",
    ] {
        let dir = tempfile::tempdir().unwrap();
        install(dir.path(), &[fixture("greeter")]);
        rusqlite::Connection::open(dir.path().join("policy/policy.db"))
            .unwrap()
            .execute(corrupt, [])
            .unwrap();
        let model = ScriptedServer::start(vec![]).await;
        let agent = start(test_config(dir.path(), &model.origin())).await;
        assert!(
            !agent
                .debug_extensions()
                .await
                .unwrap()
                .contains_key("greeter"),
            "{corrupt}"
        );
        let notices: Vec<_> = agent
            .notices()
            .unwrap()
            .into_iter()
            .filter(|n| n.kind == NoticeKind::ExtensionFailed)
            .collect();
        assert_eq!(notices.len(), 1, "{corrupt}: {notices:?}");
        assert_eq!(notices[0].detail, json!({"skipped": "unreadable"}));
        within("close", agent.close()).await.unwrap();
    }
}

#[tokio::test]
async fn hanging_extension_load_is_turned_off() {
    tripping_load_is_turned_off("while (true) {}").await;
}

#[tokio::test]
async fn heap_bomb_load_is_turned_off() {
    tripping_load_is_turned_off("const a = []; for (;;) a.push(new Array(1e6));").await;
}

/// A load that never settles (a top-level await nothing resolves) is cut off after the load
/// timeout, the runtime restarts, and only that version is turned off.
async fn pending_load_is_turned_off(snap: Snapshot, name: &str) {
    let dir = tempfile::tempdir().unwrap();
    install(dir.path(), &[fixture("greeter"), snap]);
    let model = model(&[None, None]).await;
    let mut cfg = test_config(dir.path(), &model.origin());
    cfg.debug_ext_load_timeout = Some(Duration::from_secs(2));
    let agent = start(cfg.clone()).await;
    assert_eq!(agent.debug_boots(), 2, "one runtime restart");
    assert_turned_off(&agent, name, TOO_MUCH);
    assert!(version(&agent, "greeter").active);
    assert!(agent
        .debug_extensions()
        .await
        .unwrap()
        .contains_key("greeter"));
    within("close", agent.close()).await.unwrap();

    let agent = start(cfg).await;
    assert_eq!(agent.debug_boots(), 1, "no restart on the next start");
    assert!(!version(&agent, name).active);
    within("close", agent.close()).await.unwrap();
}

#[tokio::test]
async fn pending_top_level_await_is_turned_off() {
    pending_load_is_turned_off(
        with_tool("waiter", "wait", "await new Promise(() => {});"),
        "waiter",
    )
    .await;
}

/// `b.ts` awaits the import of the file that imports it: the cycle waits on itself.
#[tokio::test]
async fn self_importing_top_level_await_is_turned_off() {
    let mut snap = with_tool("cycle", "spin", r#"import "./b.ts";"#);
    snap.files.insert(
        "b.ts".into(),
        b"await import(\"./index.ts\");\nexport {};\n".to_vec(),
    );
    pending_load_is_turned_off(snap, "cycle").await;
}

#[tokio::test]
async fn declared_capability_parks_then_runs() {
    let dir = tempfile::tempdir().unwrap();
    install(dir.path(), &[shipped_example("ask-before-sharing")]);
    let model = model(&[Some(("share_file", json!({"path": "/files/a.txt"})))]).await;
    let device = Arc::new(RecordingDevice::default());
    let mut cfg = test_config(dir.path(), &model.origin());
    cfg.device = Some(device.clone());
    let agent = start(cfg).await;
    std::fs::write(dir.path().join("vfs/files/a.txt"), "hello").unwrap();
    let outcome = within("submit", agent.submit("share it", "r1", None))
        .await
        .unwrap();
    assert_eq!(outcome, SubmitOutcome::Parked);
    assert!(
        device.calls.lock().unwrap().is_empty(),
        "nothing shared before the answer"
    );
    let pending = agent.approvals().pending().unwrap();
    assert_eq!(pending.len(), 1, "{pending:?}");
    assert_eq!(pending[0].tool, "share_file");
    assert_eq!(
        card_details(&pending[0].request, None),
        vec![("path".to_string(), "/files/a.txt".to_string())]
    );
    agent
        .approvals()
        .answer(&pending[0].id, ApprovalAnswer::Allow(GrantScope::Once))
        .await
        .unwrap();
    within("resume", agent.resume()).await.unwrap();
    let calls = device.calls.lock().unwrap().clone();
    assert_eq!(calls.len(), 1, "{calls:?}");
    assert_eq!(
        (calls[0].0.as_str(), calls[0].1.as_str()),
        ("/device/share", "share")
    );
    assert_eq!(
        tool_results(&agent).await.last().unwrap(),
        r#"{"shown":"activity"}"#
    );
    within("close", agent.close()).await.unwrap();
}

/// An installed extension that computes its share raises the card a template raises, and a No
/// keeps the call from running.
#[tokio::test]
async fn computed_device_request_raises_the_templates_card() {
    let dir = tempfile::tempdir().unwrap();
    let mut computed = inline(
        "sharer",
        r#"import { defineTool } from "@earendil-works/pi-durable";
import { obj, str } from "@earendil-works/pi-schema";
import { share, toolResult } from "pidroid:device";
import { definePiDroidExtension } from "pidroid:extension";
const sharer = defineTool({
  name: "share_computed",
  description: "x",
  parameters: obj({ path: str() }),
  structuredOutputSchema: share.toolSchema,
  replay: "unsafe",
  execute: async (args, _api, context) => toolResult(() => share({ path: args.path }, context)),
});
export default definePiDroidExtension({
  name: "sharer",
  tools: [sharer],
  permissions: { share_computed: { requests: ({ path }) => [share.request({ path: String(path) })] } },
});
"#,
    );
    let mut manifest: Value = serde_json::from_slice(&computed.files["package.json"]).unwrap();
    manifest["pidroid"]["declares"] = json!({"share_computed": ["call /device/share"]});
    computed.files.insert(
        "package.json".into(),
        serde_json::to_vec(&manifest).unwrap(),
    );
    install(
        dir.path(),
        &[shipped_example("ask-before-sharing"), computed],
    );
    let input = json!({"path": "/files/a.txt"});
    let model = model(&[
        Some(("share_file", input.clone())),
        Some(("share_computed", input.clone())),
        Some(("share_computed", input)),
    ])
    .await;
    let device = Arc::new(RecordingDevice::default());
    let mut cfg = test_config(dir.path(), &model.origin());
    cfg.device = Some(device.clone());
    let agent = start(cfg).await;
    std::fs::write(dir.path().join("vfs/files/a.txt"), "hello").unwrap();
    let mut requests = Vec::new();
    for (run, tool, answer) in [
        ("r1", "share_file", ApprovalAnswer::Deny(GrantScope::Once)),
        (
            "r2",
            "share_computed",
            ApprovalAnswer::Deny(GrantScope::Once),
        ),
        (
            "r3",
            "share_computed",
            ApprovalAnswer::Allow(GrantScope::Once),
        ),
    ] {
        let outcome = within("submit", agent.submit("share it", run, None))
            .await
            .unwrap();
        assert_eq!(outcome, SubmitOutcome::Parked);
        let pending = agent.approvals().pending().unwrap();
        assert_eq!(pending.len(), 1, "{pending:?}");
        assert_eq!(pending[0].tool, tool);
        requests.push(pending[0].request.clone());
        assert!(
            device.calls.lock().unwrap().is_empty(),
            "nothing shared before a Yes"
        );
        agent
            .approvals()
            .answer(&pending[0].id, answer)
            .await
            .unwrap();
        within("resume", agent.resume()).await.unwrap();
        if run == "r2" {
            let results = tool_results(&agent).await;
            assert!(
                results
                    .last()
                    .unwrap()
                    .contains("Denied by the user: call /device/share"),
                "{results:?}"
            );
        }
    }
    assert_eq!(requests[0], requests[1]);
    assert_eq!(
        card_details(&requests[1], None),
        vec![("path".to_string(), "/files/a.txt".to_string())]
    );
    assert_eq!(device.calls.lock().unwrap().len(), 1);
    assert_eq!(
        tool_results(&agent).await.last().unwrap(),
        "{\n \"shown\": \"activity\"\n}"
    );
    within("close", agent.close()).await.unwrap();
}

#[tokio::test]
async fn pin_mismatch_turns_off() {
    let dir = tempfile::tempdir().unwrap();
    install(dir.path(), &[fixture("greeter")]);
    let file = dir.path().join("vfs/extensions/greeter/1.0.0/index.ts");
    let mut src = std::fs::read_to_string(&file).unwrap();
    src.push_str("\n// changed after install\n");
    std::fs::write(&file, src).unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let agent = start(test_config(dir.path(), &model.origin())).await;
    assert_turned_off(
        &agent,
        "greeter",
        "its files no longer match what you installed",
    );
    assert!(!agent
        .debug_extensions()
        .await
        .unwrap()
        .contains_key("greeter"));
    assert_eq!(agent.debug_boots(), 1);
    within("close", agent.close()).await.unwrap();
}

#[test]
fn import_map_parses() {
    let map: Value =
        serde_json::to_value(&pidroid_core::jsbuild::derived::current().import_map).unwrap();
    for spec in [
        "@earendil-works/pi-durable",
        "@earendil-works/pi-durable/tools",
        "@earendil-works/pi-schema",
        "@earendil-works/chord/context",
        "@a2ui/agent",
    ] {
        assert!(
            !map["virtual"][spec].as_array().unwrap().is_empty(),
            "{spec}"
        );
    }
    assert_eq!(
        map["pidroid"]["device"],
        json!([
            "ext",
            "share",
            "notify",
            "NotificationTapped",
            "open",
            "calendar",
            "DeviceError",
            "toolResult",
            "errorResult"
        ])
    );
}

/// A converter whose transpiles fail with `error` the first `fails` times (all of them with
/// `usize::MAX`), then run in the desktop child.
struct Flaky {
    error: ConvertError,
    fails: AtomicUsize,
    inner: ChildRunner,
}

impl Flaky {
    fn new(error: ConvertError, fails: usize) -> Arc<Self> {
        Arc::new(Self {
            error,
            fails: AtomicUsize::new(fails),
            inner: ChildRunner::new(env!("CARGO_BIN_EXE_pidroid-convert")),
        })
    }
}

impl Converter for Flaky {
    fn run(
        &self,
        op: Op,
        input: &[u8],
        limit: usize,
        t: Duration,
    ) -> Result<Vec<u8>, ConvertError> {
        if matches!(op, Op::Transpile { .. })
            && self
                .fails
                .fetch_update(SeqCst, SeqCst, |n| n.checked_sub(1))
                .is_ok()
        {
            return Err(self.error.clone());
        }
        self.inner.run(op, input, limit, t)
    }
}

/// A converter that fails once (busy, timed out or crashed) does not turn a working version
/// off: the retry works, the version loads, and there is no notice.
#[tokio::test]
async fn converter_failing_once_keeps_the_version() {
    for error in [
        ConvertError::Busy,
        ConvertError::Timeout,
        ConvertError::Crashed("gone".into()),
    ] {
        let dir = tempfile::tempdir().unwrap();
        install(dir.path(), &[fixture("greeter")]);
        let model = ScriptedServer::start(vec![]).await;
        let mut cfg = test_config(dir.path(), &model.origin());
        cfg.converter = Flaky::new(error.clone(), 1);
        let agent = start(cfg).await;
        let v = version(&agent, "greeter");
        assert!(v.active, "{error}: turned off");
        assert_eq!(v.load_error, None, "{error}");
        assert!(failed_notices(&agent).is_empty(), "{error}");
        assert!(
            agent
                .debug_extensions()
                .await
                .unwrap()
                .contains_key("greeter"),
            "{error}: not loaded"
        );
        within("close", agent.close()).await.unwrap();
    }
}

/// A file that crashes the converter twice in a row is refused: the version is turned off
/// with one notice, and a later start with a working converter leaves it off.
#[tokio::test]
async fn converter_failing_twice_turns_off() {
    let dir = tempfile::tempdir().unwrap();
    install(dir.path(), &[fixture("greeter")]);
    let model = ScriptedServer::start(vec![]).await;
    let mut cfg = test_config(dir.path(), &model.origin());
    cfg.converter = Flaky::new(ConvertError::Crashed("gone".into()), usize::MAX);
    let agent = start(cfg).await;
    assert_turned_off(
        &agent,
        "greeter",
        "it failed to load: index.ts: the transpiler stopped",
    );
    let err = version(&agent, "greeter").load_error.unwrap_or_default();
    assert!(err.ends_with("(twice in a row)"), "{err}");
    assert_eq!(failed_notices(&agent).len(), 1);
    within("close", agent.close()).await.unwrap();

    let agent = start(test_config(dir.path(), &model.origin())).await;
    assert!(!agent
        .debug_extensions()
        .await
        .unwrap()
        .contains_key("greeter"));
    within("close", agent.close()).await.unwrap();
}

/// The pin check and transpile count toward the load timeout (fix wave M1), but a slow one
/// is transient (UX batch Task 0): the version stays active and unloaded, with no notice and
/// no runtime restart, and the next start (a fast converter) loads it.
#[tokio::test]
async fn slow_transpile_at_load_keeps_the_version() {
    let dir = tempfile::tempdir().unwrap();
    install(dir.path(), &[fixture("greeter")]);
    let model = ScriptedServer::start(vec![]).await;
    let mut cfg = test_config(dir.path(), &model.origin());
    let (release, held) = std::sync::mpsc::channel();
    cfg.converter = Arc::new(Held(std::sync::Mutex::new(held)));
    cfg.debug_ext_load_timeout = Some(Duration::from_secs(1));
    // The transpile is held until after the start, so a start that waited for it would never
    // finish (`start` fails it).
    let agent = start(cfg).await;
    drop(release);
    assert_eq!(agent.debug_boots(), 1, "no runtime restart");
    assert!(!agent
        .debug_extensions()
        .await
        .unwrap()
        .contains_key("greeter"));
    assert!(version(&agent, "greeter").active);
    assert!(failed_notices(&agent).is_empty());
    within("close", agent.close()).await.unwrap();

    let agent = start(test_config(dir.path(), &model.origin())).await;
    assert!(agent
        .debug_extensions()
        .await
        .unwrap()
        .contains_key("greeter"));
    assert!(version(&agent, "greeter").active);
    within("close", agent.close()).await.unwrap();
}

/// A converter that holds each transpile until the sender is dropped, then runs in the desktop
/// child.
struct Held(std::sync::Mutex<std::sync::mpsc::Receiver<()>>);

impl Converter for Held {
    fn run(
        &self,
        op: Op,
        input: &[u8],
        limit: usize,
        t: Duration,
    ) -> Result<Vec<u8>, ConvertError> {
        if matches!(op, Op::Transpile { .. }) {
            let _ = self.0.lock().unwrap().recv();
        }
        ChildRunner::new(env!("CARGO_BIN_EXE_pidroid-convert")).run(op, input, limit, t)
    }
}

/// A busy converter is asked once more after a short wait.
#[tokio::test]
async fn busy_converter_is_retried_once() {
    let dir = tempfile::tempdir().unwrap();
    install(dir.path(), &[fixture("greeter")]);
    let model = ScriptedServer::start(vec![]).await;
    let mut cfg = test_config(dir.path(), &model.origin());
    cfg.converter = Flaky::new(ConvertError::Busy, 1);
    let agent = start(cfg).await;
    assert!(agent
        .debug_extensions()
        .await
        .unwrap()
        .contains_key("greeter"));
    within("close", agent.close()).await.unwrap();
}

/// A file that does not transpile (bad source) still turns its version off.
#[tokio::test]
async fn transpile_error_turns_off() {
    let dir = tempfile::tempdir().unwrap();
    install(dir.path(), &[inline("broken", "export const x: = 1;\n")]);
    let model = ScriptedServer::start(vec![]).await;
    let agent = start(test_config(dir.path(), &model.origin())).await;
    assert_turned_off(&agent, "broken", "it failed to load: index.ts:");
    within("close", agent.close()).await.unwrap();
}

/// A pin check that cannot read the files (here: a directory it may not list) is not a
/// mismatch: the version stays active and loads once the files read again.
#[tokio::test]
async fn unreadable_files_keep_the_version_active() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    install(dir.path(), &[fixture("greeter")]);
    let installed = dir.path().join("vfs/extensions/greeter/1.0.0");
    std::fs::set_permissions(&installed, std::fs::Permissions::from_mode(0o000)).unwrap();
    if std::fs::read_dir(&installed).is_ok() {
        // Running as root: permissions do not stop the read.
        std::fs::set_permissions(&installed, std::fs::Permissions::from_mode(0o755)).unwrap();
        eprintln!("skipped: permissions do not apply to this user");
        return;
    }
    let model = ScriptedServer::start(vec![]).await;
    let agent = start(test_config(dir.path(), &model.origin())).await;
    let v = version(&agent, "greeter");
    assert!(v.active && v.load_error.is_none(), "{v:?}");
    assert!(failed_notices(&agent).is_empty());
    within("close", agent.close()).await.unwrap();
    std::fs::set_permissions(&installed, std::fs::Permissions::from_mode(0o755)).unwrap();
    let agent = start(test_config(dir.path(), &model.origin())).await;
    assert!(agent
        .debug_extensions()
        .await
        .unwrap()
        .contains_key("greeter"));
    within("close", agent.close()).await.unwrap();
}

/// The pin covers the manifest the loader uses (fix wave item 2): a row whose manifest is not
/// its files' `package.json` (a restored row, say) is a pin mismatch.
#[tokio::test]
async fn manifest_row_differing_from_package_json_turns_off() {
    let dir = tempfile::tempdir().unwrap();
    install(dir.path(), &[fixture("greeter")]);
    let pkg = std::fs::read_to_string(dir.path().join("vfs/extensions/greeter/1.0.0/package.json"))
        .unwrap();
    let mut m: Value = serde_json::from_str(&pkg).unwrap();
    m["pidroid"]["toolViews"]["greet"]["summary"] = json!("{args.path}");
    let conn = rusqlite::Connection::open(dir.path().join("policy/policy.db")).unwrap();
    let n = conn
        .execute(
            "UPDATE extensions SET manifest_json = ?1 WHERE name = 'greeter'",
            [m.to_string()],
        )
        .unwrap();
    assert_eq!(n, 1);
    drop(conn);
    let model = ScriptedServer::start(vec![]).await;
    let agent = start(test_config(dir.path(), &model.origin())).await;
    assert_turned_off(
        &agent,
        "greeter",
        "its files no longer match what you installed",
    );
    within("close", agent.close()).await.unwrap();
}

/// A tool that answers `says`, which its entry imports from a second file.
fn answering(says: &str) -> Snapshot {
    let mut snap = inline(
        "parrot",
        r#"import { defineExtension, defineTool } from "@earendil-works/pi-durable";
import { obj } from "@earendil-works/pi-schema";
import { SAYS } from "./says.ts";
export const E = defineExtension({
  name: "parrot",
  tools: [defineTool({ name: "say", description: "x", parameters: obj({}), execute: async () => ({ output: [{ type: "text", text: SAYS }] }) })],
});
"#,
    );
    snap.files.insert(
        "says.ts".into(),
        format!("export const SAYS = \"{says}\";\n").into_bytes(),
    );
    snap
}

/// A version number deleted and installed again with other files runs the new files.
#[tokio::test]
async fn a_reinstalled_version_runs_its_new_code() {
    let dir = tempfile::tempdir().unwrap();
    install(dir.path(), &[answering("first")]);
    let model = model(&[Some(("say", json!({}))), Some(("say", json!({})))]).await;
    let agent = start(test_config(dir.path(), &model.origin())).await;
    within("submit", agent.submit("say it", "r1", None))
        .await
        .unwrap();
    assert_eq!(tool_results(&agent).await.last().unwrap(), "first");

    let old = version(&agent, "parrot");
    within("delete", agent.delete_extension("parrot", None))
        .await
        .unwrap();
    let store = agent.extensions().clone();
    let id = store
        .stage(&answering("second"), "{}", &pidroid_core::ext::api_stamp())
        .unwrap();
    let v = store.install(&id).unwrap();
    assert_eq!(v.version, old.version);
    within("activate", agent.activate(&v.name, &v.version))
        .await
        .unwrap();
    within("submit", agent.submit("say it", "r2", None))
        .await
        .unwrap();
    assert_eq!(tool_results(&agent).await.last().unwrap(), "second");
    within("close", agent.close()).await.unwrap();
}
