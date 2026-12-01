//! Plan 2a Task 7: installed extensions load after boot and before resume, through the module
//! loader (`ext::loader`): the import map's virtual modules are the bundle's own instances,
//! `pidroid:*` instances carry the name Rust read from the verified manifest, imports out of an
//! extension are refused, and a load that fails, hangs or allocates without bound turns that
//! version off with an `ExtensionFailed` notice instead of looping.

mod common;

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use common::test_config;
use pidroid_core::agent::{Agent, AgentConfig, AgentError, SubmitOutcome};
use pidroid_core::broker::capability::card_fields;
use pidroid_core::broker::{ApprovalAnswer, GrantScope};
use pidroid_core::datadir::DataDir;
use pidroid_core::device::RecordingDevice;
use pidroid_core::ext::{read_draft, ExtensionStore, ExtensionVersion, Snapshot};
use pidroid_core::policy::{NoticeKind, PolicyStore};
use pidroid_core::runtime::Message;
use serde_json::{json, Value};
use test_support::{ScriptedServer, Step};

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

/// An extension `name` 1.0.0 whose one entry is `index_ts`.
fn inline(name: &str, index_ts: &str) -> Snapshot {
    let pkg = json!({
        "name": name,
        "version": "1.0.0",
        "pidroid": {"extensions": ["./index.ts"], "test": "./test.ts"},
    });
    Snapshot {
        files: [
            (
                "package.json".to_string(),
                serde_json::to_vec(&pkg).unwrap(),
            ),
            ("index.ts".to_string(), index_ts.as_bytes().to_vec()),
            (
                "test.ts".to_string(),
                b"export function run(): void {}\n".to_vec(),
            ),
        ]
        .into_iter()
        .collect(),
    }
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

/// Installs and activates each of `snaps` in the data directory `dir` (no agent running), as
/// the trusted install flow does.
fn install(dir: &Path, snaps: &[Snapshot]) {
    let data = Arc::new(DataDir::open(dir.to_path_buf()).unwrap());
    let policy = PolicyStore::in_data_dir(data.clone()).unwrap();
    let store = ExtensionStore::new(data, policy).unwrap();
    for snap in snaps {
        let id = store.stage(snap, "{}").unwrap();
        let v = store.install(&id).unwrap();
        store.set_active(&v.name, Some(&v.version)).unwrap();
    }
}

/// A fixture as one `Chunk` per SSE event, then `End`.
fn script(fixture: &str) -> Vec<Step> {
    let mut steps: Vec<Step> = fixture
        .split_inclusive("\n\n")
        .map(|ev| Step::Chunk(ev.as_bytes().to_vec()))
        .collect();
    steps.push(Step::End);
    steps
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

async fn within<T>(what: &str, f: impl std::future::Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(120), f)
        .await
        .unwrap_or_else(|_| panic!("{what} did not finish within 120 s"))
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

async fn tool_results(agent: &Agent) -> Vec<String> {
    let out = agent
        .debug_call("agent", "debugToolResults", "[]")
        .await
        .unwrap();
    serde_json::from_str(&out).unwrap()
}

async fn tool_details(agent: &Agent) -> Vec<Value> {
    let out = agent
        .debug_call("agent", "debugToolDetails", "[]")
        .await
        .unwrap();
    serde_json::from_str(&out).unwrap()
}

fn version(agent: &Agent, name: &str) -> ExtensionVersion {
    agent
        .extensions()
        .versions()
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

#[tokio::test]
async fn pidroid_instance_carries_the_rust_name() {
    let dir = tempfile::tempdir().unwrap();
    install(dir.path(), &[fixture("notifier")]);
    let model = model(&[Some(("notify_user", json!({"text": "tea"})))]).await;
    let device = Arc::new(RecordingDevice::default());
    let mut cfg = test_config(dir.path(), &model.origin());
    cfg.device = Some(device.clone());
    let agent = start(cfg).await;
    let outcome = within("submit", agent.submit("remind me", "r1", None))
        .await
        .unwrap();
    assert_eq!(outcome, SubmitOutcome::Answered);
    assert_eq!(
        tool_results(&agent).await.last().unwrap(),
        "notified (activity), open: CapabilityRequired"
    );
    assert_eq!(device.calls.lock().unwrap().len(), 1);

    // A name Rust did not load is refused, whatever the runtime sends.
    for (host_fn, args) in [
        (
            "device_call",
            json!({"ext": "ghost", "op": "notify.post", "args": {"title": "t", "text": "x"}}),
        ),
        (
            "surface_update",
            json!({"ext": "ghost", "surfaceId": "s", "path": "/t", "value": 1}),
        ),
        (
            "device_call",
            json!({"op": "notify.post", "args": {"title": "t", "text": "x"}}),
        ),
    ] {
        let err = agent
            .debug_host_call(host_fn, Message::json(args.to_string()))
            .await
            .unwrap_err();
        assert!(
            err.starts_with("BadHandle: unknown extension"),
            "{host_fn}: {err}"
        );
    }
    let err = agent
        .debug_host_call(
            "device_call",
            Message::json(
                json!({"ext": "ghost", "op": "notify.post", "args": {"title": "t", "text": "x"}})
                    .to_string(),
            ),
        )
        .await
        .unwrap_err();
    assert_eq!(err, "BadHandle: unknown extension ghost");
    assert_eq!(device.calls.lock().unwrap().len(), 1);
    within("close", agent.close()).await.unwrap();

    let data = Arc::new(DataDir::open(dir.path().to_path_buf()).unwrap());
    let policy = PolicyStore::in_data_dir(data).unwrap();
    let rows = policy.audit_tail(200).unwrap();
    // The refused `open` is audited under the name Rust bound the instance to.
    let refused: Vec<_> = rows
        .iter()
        .filter(|r| r.kind == "CapabilityRequired")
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
        "it failed to load: tool \"write\" is already provided by fs-tools",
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

#[tokio::test]
async fn hanging_extension_load_is_turned_off() {
    tripping_load_is_turned_off("while (true) {}").await;
}

#[tokio::test]
async fn heap_bomb_load_is_turned_off() {
    tripping_load_is_turned_off("const a = []; for (;;) a.push(new Array(1e6));").await;
}

#[tokio::test]
async fn declared_capability_parks_then_runs() {
    let dir = tempfile::tempdir().unwrap();
    install(dir.path(), &[fixture("ask-before-sharing")]);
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
        card_fields(&pending[0].request),
        vec![
            ("op", "share".to_string()),
            ("path", "/files/a.txt".to_string())
        ]
    );
    agent
        .approvals()
        .answer(&pending[0].id, ApprovalAnswer::Allow(GrantScope::Once))
        .await
        .unwrap();
    within("resume", agent.resume()).await.unwrap();
    let calls = device.calls.lock().unwrap().clone();
    assert_eq!(calls.len(), 1, "{calls:?}");
    assert_eq!(calls[0].0, "share");
    assert_eq!(
        tool_results(&agent).await.last().unwrap(),
        "Share sheet for /files/a.txt shown on screen."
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
    let map: Value = serde_json::from_str(pidroid_core::ext::IMPORT_MAP).unwrap();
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
        json!(["ext", "share", "notify", "open"])
    );
}
