//! The codemode built-in (plan 2c Task 3): pi-durable's `createCodemodeExtension` over the
//! native remote (`runtime-js/src/codemode-remote.ts`), installed by default with upstream's
//! chaining guideline (pi-coding-agent 1.8.0 `dist/extensions/codemode/tool.js` L44) as its own
//! prompt section, and Stop killing a script's child at once, also mid-native-call.
//!
//! Each fixture `fixtures/codemode_<name>.sse` is one model answer calling `codemode` with a
//! script; every later request gets the hello fixture. The scripts call the test-only
//! `debug_count` tool, which appends a line to `/workspace/debug-count.txt` and returns the
//! file's line count.

use crate::common;

use common::{framed, script, tool_results, within, Answers};

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use common::{test_config, tool_details, TEST_KEY};
use pidroid_core::agent::{store_provider_key, Agent, AgentConfig, AgentError, SubmitOutcome};
use pidroid_core::app::{App, AppConfig, AppError, AppStatus};
use pidroid_core::broker::capability::{Defaults, Mode};
use pidroid_core::broker::card::card_details;
use pidroid_core::broker::{
    ApprovalAnswer, ApprovalChannel, Broker, GrantScope, PendingApproval, SystemClock,
};
use pidroid_core::policy::{NoticeKind, PolicyStore};
use pidroid_core::waker::{RecordingPlatform, WakePlan};
use serde_json::{json, Value};
use test_support::{ScriptedServer, Step};

const HELLO: &str = include_str!("fixtures/anthropic_hello.sse");
/// Three `debug_count` calls in a row, then `read` of the file they wrote.
const CHAIN: &str = include_str!("fixtures/codemode_chain.sse");
/// Looks for `codemode` in `ALL_TOOLS` and `searchTools()`, and tries to call it.
const NESTED: &str = include_str!("fixtures/codemode_nested.sse");
/// 2,000 console lines under a budget of 100 tokens.
const SPILL: &str = include_str!("fixtures/codemode_spill.sse");
/// A text, a `debug_count` call and a console line, then a throw.
const FAIL: &str = include_str!("fixtures/codemode_fail.sse");
/// `new Array(2 ** 32 - 1).join("")`: native work with no tool call.
const SPIN: &str = include_str!("fixtures/codemode_spin.sse");
/// `return "after the stops"`.
const AFTER: &str = include_str!("fixtures/codemode_after.sse");

/// Upstream's guideline, verbatim (pi-coding-agent 1.8.0 `tool.js` L44; plan 2c "Copy").
const GUIDELINE: &str = "Use codemode to batch independent tool calls (Promise.allSettled), chain them, or filter large output, instead of many separate calls.";
/// What the section adds on time, since a script and an extension would give different local dates.
const TIME_NOTE: &str = "Codemode scripts run in UTC, whatever the phone's time zone, and have no `Intl`. When a script needs a local date or time, take the phone's zone and today's date from this prompt and write them into the script, with the offset (2027-01-04T21:00:00+01:00).";

/// One test at a time within a process. nextest runs each test in its own process, so this no longer
/// serialises anything; the "timing" test group in .config/nextest.toml does (the Stop test tells
/// its script's child from the others by being the only test running scripts).
static SERIAL: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Requests get `answers` in order, then the hello fixture.
async fn server(answers: &[&str]) -> ScriptedServer {
    let mut scripts: Vec<_> = answers.iter().map(|a| script(a)).collect();
    scripts.extend((0..4).map(|_| script(HELLO)));
    ScriptedServer::start(vec![("/v1/messages", scripts)]).await
}

/// An agent on `dir` with the debug tools.
async fn start(dir: &Path, server: &ScriptedServer) -> Agent {
    start_with(dir, server, true).await
}

/// An agent on `dir`, with the debug tools (and the test model provider) when `debug_tools`.
async fn start_with(dir: &Path, server: &ScriptedServer, debug_tools: bool) -> Agent {
    let mut cfg = test_config(dir, &server.origin());
    cfg.debug_tools = debug_tools;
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

/// The host path of VFS path `vfs` under data dir `dir`.
fn host_path(dir: &Path, vfs: &str) -> std::path::PathBuf {
    dir.join("vfs").join(vfs.trim_start_matches('/'))
}

/// Every string anywhere in `v`.
fn strings(v: &Value, out: &mut Vec<String>) {
    match v {
        Value::String(s) => out.push(s.clone()),
        Value::Array(a) => a.iter().for_each(|x| strings(x, out)),
        Value::Object(o) => o.values().for_each(|x| strings(x, out)),
        _ => {}
    }
}

/// Request `i`'s body.
fn request(server: &ScriptedServer, i: usize) -> Value {
    serde_json::from_slice(&server.requests()[i].body).unwrap()
}

/// Runs one turn whose model calls `codemode` with `fixture`'s script; returns the script's
/// result text and details, with the agent (still open) and no approval asked.
async fn one_script(dir: &Path, fixture: &str) -> (Agent, String, Value) {
    let server = server(&[fixture]).await;
    let agent = start(dir, &server).await;
    within("submit", agent.submit("run it", "r1", None))
        .await
        .unwrap();
    assert!(
        agent.approvals().pending().unwrap().is_empty(),
        "a card was asked"
    );
    let results = tool_results(&agent).await;
    let details = tool_details(&agent).await;
    assert_eq!(results.len(), 1, "{results:?}");
    (agent, results[0].clone(), details[0].clone())
}

/// The names and statuses of the script's nested calls (`CodemodeToolDetails.calls`).
fn calls(details: &Value) -> Vec<(String, String)> {
    details["calls"]
        .as_array()
        .unwrap_or_else(|| panic!("no calls in {details}"))
        .iter()
        .map(|c| {
            (
                c["name"].as_str().unwrap().to_string(),
                c["status"].as_str().unwrap().to_string(),
            )
        })
        .collect()
}

/// One script chains four calls in sequence: three `debug_count`s, then `read` of the file they wrote.
#[tokio::test(flavor = "multi_thread")]
async fn script_chains_tools() {
    let _serial = SERIAL.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let (agent, text, details) = one_script(dir.path(), CHAIN).await;
    assert!(text.contains("count 3, file "), "{text}");
    let file =
        std::fs::read_to_string(host_path(dir.path(), "/workspace/debug-count.txt")).unwrap();
    assert_eq!(file.lines().count(), 3, "{file:?}");
    let ok = |n: &str| (n.to_string(), "ok".to_string());
    assert_eq!(
        calls(&details),
        [
            ok("debug_count"),
            ok("debug_count"),
            ok("debug_count"),
            ok("read")
        ]
    );
    assert_eq!(details["_pidroid"]["ext"], "codemode", "{details}");
    within("close", agent.close()).await.unwrap();
}

/// Every request carries the `codemode` tool, upstream's `codemode` section listing the tools
/// scripts can call, and the guideline as its own section, once.
#[tokio::test(flavor = "multi_thread")]
async fn prompt_has_codemode_section_and_guideline() {
    let _serial = SERIAL.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let server = server(&[]).await;
    let agent = start(dir.path(), &server).await;
    within("submit", agent.submit("hello", "r1", None))
        .await
        .unwrap();
    let body = request(&server, 0);
    let tools: Vec<&str> = body["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert!(tools.contains(&"codemode"), "{tools:?}");
    let mut texts = vec![];
    strings(&body["system"], &mut texts);
    let system = texts.join("\n");
    let guideline =
        format!("<codemode_guideline>\n{GUIDELINE}\n{TIME_NOTE}\n</codemode_guideline>");
    assert_eq!(system.matches(&guideline).count(), 1, "{system}");
    let section = system
        .split("<codemode>")
        .nth(1)
        .and_then(|s| s.split("</codemode>").next())
        .unwrap_or_else(|| panic!("no codemode section in {system}"));
    // The section lists the namespaces scripts can call, not the tools the model is offered.
    assert!(tools.contains(&"debug_count"), "{tools:?}");
    assert!(section.contains(r#"api("<namespace>")"#), "{section}");
    assert!(section.contains("- calendar:"), "{section}");
    // `models.*` runs on internal tools (`callers: ["tools"]`): never offered to the model.
    assert!(
        !tools.iter().any(|t| t.starts_with("pi.codemode.")),
        "{tools:?}"
    );
    within("close", agent.close()).await.unwrap();
}

/// `codemode` is a model-only tool (`callers: ["model"]`, pi-durable 1.8.0 `codemode.js` L72): a
/// script neither sees nor can call it.
#[tokio::test(flavor = "multi_thread")]
async fn scripts_cannot_start_scripts() {
    let _serial = SERIAL.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let (agent, text, details) = one_script(dir.path(), NESTED).await;
    assert!(text.contains("listed: false"), "{text}");
    assert!(text.contains("found: false"), "{text}");
    assert!(
        text.contains("nested script refused: tools.codemode does not exist"),
        "{text}"
    );
    assert!(!text.contains("nested script ran"), "{text}");
    assert!(calls(&details).is_empty(), "{details}");
    within("close", agent.close()).await.unwrap();
}

/// Output past `max_output_tokens` is cut, and the full text goes to a temp file in
/// `/workspace`, which needs no card.
#[tokio::test(flavor = "multi_thread")]
async fn output_spill_needs_no_card() {
    let _serial = SERIAL.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let (agent, text, details) = one_script(dir.path(), SPILL).await;
    let path = details["fullOutputPath"]
        .as_str()
        .unwrap_or_else(|| panic!("no fullOutputPath in {details}"));
    assert!(path.starts_with("/workspace/"), "{path}");
    assert!(text.contains(path), "{text}");
    assert!(
        !text.contains("line 1000\n"),
        "the text was not cut: {text}"
    );
    let full = std::fs::read_to_string(host_path(dir.path(), path)).unwrap();
    assert!(
        full.contains("line 0\n") && full.contains("line 1999"),
        "{full}"
    );
    within("close", agent.close()).await.unwrap();
}

/// A script that throws after some work fails with its error, and keeps what it printed and
/// the calls it made.
#[tokio::test(flavor = "multi_thread")]
async fn failed_script_keeps_partial_output() {
    let _serial = SERIAL.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let (agent, text, details) = one_script(dir.path(), FAIL).await;
    for want in ["before the call", "counted 1", "boom after the call"] {
        assert!(text.contains(want), "{want:?} missing from {text}");
    }
    assert_eq!(
        calls(&details),
        [("debug_count".to_string(), "ok".to_string())]
    );
    within("close", agent.close()).await.unwrap();
}

/// This test process's live `pidroid-codemode` children.
fn codemode_children() -> BTreeSet<u32> {
    let me = std::process::id();
    let mut out = BTreeSet::new();
    for entry in std::fs::read_dir("/proc").unwrap().flatten() {
        let Ok(pid) = entry.file_name().to_string_lossy().parse::<u32>() else {
            continue;
        };
        let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) else {
            continue;
        };
        // `pid (comm) state ppid …`; comm is cut to 15 bytes.
        let Some((head, rest)) = stat.rsplit_once(") ") else {
            continue;
        };
        let comm = head.split_once(" (").map_or("", |(_, c)| c);
        let ppid = rest.split(' ').nth(1).and_then(|p| p.parse::<u32>().ok());
        if comm.starts_with("pidroid-codemod") && ppid == Some(me) {
            out.insert(pid);
        }
    }
    out
}

fn alive(pid: u32) -> bool {
    Path::new(&format!("/proc/{pid}")).exists()
}

/// Waits for a new codemode child (not in `before`) and returns it.
async fn new_child(before: &BTreeSet<u32>) -> u32 {
    within("the script's child", async {
        loop {
            if let Some(pid) = codemode_children().difference(before).next() {
                return *pid;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
}

/// Stops the turn while its script computes natively with no tool call pending; returns how
/// long the child lived after the Stop.
async fn stop_spinning_script(agent: &Agent, request_id: &str) -> Duration {
    let before = codemode_children();
    let submit = agent.submit("spin", request_id, None);
    let stop = async {
        let pid = new_child(&before).await;
        // Well into the native call.
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(alive(pid), "the script's child is computing");
        let stopped = Instant::now();
        agent.debug_call("agent", "debugAbort", "[]").await.unwrap();
        within("the child's death", async {
            while alive(pid) {
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
        })
        .await;
        stopped.elapsed()
    };
    let (submitted, lived) = tokio::join!(within("submit", submit), stop);
    // The turn ends aborted.
    if let Err(e) = submitted {
        assert!(e.to_string().contains("aborted"), "{e}");
    }
    lived
}

/// Review Focus 7, Task 2 review M1: Stop kills a script's child within 200 ms although the
/// script computes natively and has no tool call pending, and frees its slot. Two stops in a
/// row would hold both slots (`MAX_CODEMODE_VMS`) for up to the 10 s compute limit if they
/// leaked; the script after them starts at once.
#[tokio::test(flavor = "multi_thread")]
async fn stop_kills_script_mid_native_call() {
    let _serial = SERIAL.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let server = server(&[SPIN, SPIN, AFTER]).await;
    let agent = start(dir.path(), &server).await;
    for request_id in ["r1", "r2"] {
        let lived = stop_spinning_script(&agent, request_id).await;
        assert!(
            lived < Duration::from_millis(200),
            "the child lived {lived:?} after Stop"
        );
    }
    let started = Instant::now();
    within("submit", agent.submit("after", "r3", None))
        .await
        .unwrap();
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "the third script waited {:?} for a slot",
        started.elapsed()
    );
    let results = tool_results(&agent).await;
    assert!(
        results.last().unwrap().contains("after the stops"),
        "{results:?}"
    );
    assert!(codemode_children().is_empty());
    within("close", agent.close()).await.unwrap();
}

// Task 5m: `models.*` (pi-durable 1.8.0 `dist/codemode/models.js`). The catalog is the Harness's
// pi-ai `Models`; `classify()` and `generateImages()` run as nested calls of the internal tools
// `pi.codemode.models.*` (`codemode.js` L648–668), through the gate and the provider's auth.

/// The test model provider's routes (`runtime-js/src/harness-adapter.ts`, `debugModelProvider`),
/// on the configured provider's origin.
const CLASSIFY_PATH: &str = "/v1/pidroid-test/classify";
const IMAGES_PATH: &str = "/v1/pidroid-test/images";
/// A 1×1 PNG, base64.
const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";
/// A context `classify()` accepts.
const QUESTION: &str = r#"{ state: { x: 1 }, questions: { q: { type: "bool", instructions: "Is x one?", criteria: { true: "yes", false: "no" } } } }"#;

/// One model answer calling `codemode` with `code`, as SSE.
fn codemode_sse(code: &str) -> String {
    let ev = |t: &str, d: Value| format!("event: {t}\ndata: {d}\n\n");
    [
        ev(
            "message_start",
            json!({"type":"message_start","message":{"id":"msg_models","type":"message","role":"assistant","model":"test-model","content":[],"stop_reason":null,"stop_sequence":null,"usage":{"input_tokens":10,"output_tokens":0}}}),
        ),
        ev(
            "content_block_start",
            json!({"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":"toolu_models","name":"codemode","input":{}}}),
        ),
        ev(
            "content_block_delta",
            json!({"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":json!({ "code": code }).to_string()}}),
        ),
        ev(
            "content_block_stop",
            json!({"type":"content_block_stop","index":0}),
        ),
        ev(
            "message_delta",
            json!({"type":"message_delta","delta":{"stop_reason":"tool_use","stop_sequence":null},"usage":{"output_tokens":12}}),
        ),
        ev("message_stop", json!({"type":"message_stop"})),
    ]
    .concat()
}

/// A JSON response with `body`.
fn json_reply(body: Value) -> Vec<Step> {
    vec![
        Step::Header("content-type", "application/json".into()),
        Step::Chunk(body.to_string().into_bytes()),
        Step::End,
    ]
}

/// `/v1/messages` answers `answers` in order, then hello; the test provider's routes answer
/// `classify` and `images`.
async fn models_server(
    answers: &[&str],
    classify: Vec<Vec<Step>>,
    images: Vec<Vec<Step>>,
) -> ScriptedServer {
    let mut messages: Vec<_> = answers.iter().map(|a| script(a)).collect();
    messages.extend((0..4).map(|_| script(HELLO)));
    ScriptedServer::start(vec![
        ("/v1/messages", messages),
        (CLASSIFY_PATH, classify),
        (IMAGES_PATH, images),
    ])
    .await
}

/// The JSON line the script wrote that starts with `{"<key>"`.
fn script_json(text: &str, key: &str) -> Value {
    let start = text
        .find(&format!("{{\"{key}\""))
        .unwrap_or_else(|| panic!("no {key} line in {text}"));
    serde_json::from_str(text[start..].lines().next().unwrap())
        .unwrap_or_else(|e| panic!("{e}: {text}"))
}

/// With only Anthropic keyed (no test provider), a script sees upstream's catalog: available chat
/// models, no available classifier (keyless providers' classifiers are listed) and no image model. `classify()` of a chat model and `generateImages()`
/// of an unknown model reject with upstream's errors, which the script catches; the script
/// completes, no card is asked, its child is gone, and the next turn runs.
#[tokio::test(flavor = "multi_thread")]
async fn models_with_only_anthropic() {
    let _serial = SERIAL.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let code = format!(
        r#"const chat = await models.getAvailableOfType("chat");
const classifiers = await models.getAvailableOfType("classifier");
const listed = await models.getModelsOfType("classifier");
const images = await models.getAvailableOfType("image");
const errors = [];
for (const call of [
  () => models.classify(chat[0], {QUESTION}),
  () => models.generateImages({{ provider: "anthropic", id: "no-such-image-model" }}, {{ input: [{{ type: "text", text: "a dot" }}] }}),
]) {{
  try {{ await call(); errors.push("resolved"); }} catch (e) {{ errors.push(e.message); }}
}}
text(JSON.stringify({{ chat: chat.length, classifiers: classifiers.length, listed: listed.length, images: images.length, errors }}));"#
    );
    let server = models_server(&[&codemode_sse(&code)], vec![], vec![]).await;
    let agent = start_with(dir.path(), &server, false).await;
    within("submit", agent.submit("run it", "r1", None))
        .await
        .unwrap();
    assert!(agent.approvals().pending().unwrap().is_empty());
    let results = tool_results(&agent).await;
    let text = &results[0];
    assert!(
        text.starts_with(&framed("codemode", "Script completed")),
        "{text}"
    );
    let seen = script_json(text, "chat");
    assert!(seen["chat"].as_u64().unwrap() > 0, "{seen}");
    // Every provider is registered, so keyless providers' classifiers are
    // listed, but only a provider with a stored key is available.
    assert_eq!(seen["classifiers"], 0, "{seen}");
    assert!(seen["listed"].as_u64().unwrap() > 0, "{seen}");
    assert_eq!(seen["images"], 0, "{seen}");
    let errors = seen["errors"].as_array().unwrap();
    assert!(
        errors[0]
            .as_str()
            .unwrap()
            .contains("is a chat model, not a classifier model"),
        "{seen}"
    );
    assert!(
        errors[1]
            .as_str()
            .unwrap()
            .contains("Unknown image model \"anthropic/no-such-image-model\""),
        "{seen}"
    );
    let details = tool_details(&agent).await;
    let error = |n: &str| (n.to_string(), "error".to_string());
    assert_eq!(
        calls(&details[0]),
        [error("models.classify"), error("models.generateImages")]
    );
    assert!(codemode_children().is_empty());
    // Only `/v1/messages` was asked.
    assert!(
        server.requests().iter().all(|r| r.path == "/v1/messages"),
        "{:?}",
        server.requests()
    );
    within("next turn", agent.submit("again", "r2", None))
        .await
        .unwrap();
    within("close", agent.close()).await.unwrap();
}

/// The test model provider, registered with pi-ai's `Models.setProvider` as `anthropicProvider()`
/// is, shows up in the catalog with no codemode change: a script classifies and generates an
/// image with it. Its requests carry the key Rust swapped in for the placeholder, each call is a
/// nested call in the result's details with its usage in the session's `pi.usage.tools`, and the
/// image passes the core's MIME re-check into the result the model sees next.
#[tokio::test(flavor = "multi_thread")]
async fn models_from_a_registered_provider() {
    let _serial = SERIAL.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let code = format!(
        r#"const [classifier] = await models.getAvailableOfType("classifier");
const [painter] = await models.getAvailableOfType("image");
const verdict = await models.classify(classifier, {QUESTION});
const painted = await models.generateImages(painter, {{ input: [{{ type: "text", text: "a dot" }}] }});
image(painted.output[0]);
text(JSON.stringify({{ classifier: `${{classifier.provider}}/${{classifier.id}}`, painter: `${{painter.provider}}/${{painter.id}}`, headers: "headers" in classifier, answers: verdict.answers, stop: verdict.stopReason, painted: painted.stopReason, internal: ALL_TOOLS.filter(t => t.name.startsWith("pi.")).length }}));"#
    );
    let server = models_server(
        &[&codemode_sse(&code)],
        vec![json_reply(
            json!({ "answers": { "q": { "type": "bool", "probability": 0.9 } }, "usage": { "input": 7, "output": 1 } }),
        )],
        vec![json_reply(
            json!({ "images": [PNG], "usage": { "input": 3, "output": 5 } }),
        )],
    )
    .await;
    let agent = start(dir.path(), &server).await;
    within("submit", agent.submit("run it", "r1", None))
        .await
        .unwrap();
    assert!(agent.approvals().pending().unwrap().is_empty());
    let results = tool_results(&agent).await;
    let text = &results[0];
    assert!(
        text.starts_with(&framed("codemode", "Script completed")),
        "{text}"
    );
    let seen = script_json(text, "classifier");
    assert_eq!(
        seen,
        json!({
            "classifier": "pidroid-test/test-classifier",
            "painter": "pidroid-test/test-image",
            "headers": false,
            "answers": { "q": { "type": "bool", "probability": 0.9 } },
            "stop": "stop",
            "painted": "stop",
            "internal": 0,
        })
    );
    let details = tool_details(&agent).await;
    let ok = |n: &str| (n.to_string(), "ok".to_string());
    assert_eq!(
        calls(&details[0]),
        [ok("models.classify"), ok("models.generateImages")]
    );
    // The provider's requests: the placeholder was swapped for the key in Rust.
    let requests = server.requests();
    let classify = requests
        .iter()
        .find(|r| r.path == CLASSIFY_PATH)
        .expect("a classify request");
    let key = |r: &test_support::Recorded| {
        r.headers
            .iter()
            .find(|(k, _)| k == "x-api-key")
            .map(|(_, v)| v.clone())
    };
    assert_eq!(key(classify).as_deref(), Some(TEST_KEY));
    let body: Value = serde_json::from_slice(&classify.body).unwrap();
    assert_eq!(body["state"], json!({ "x": 1 }), "{body}");
    let images = requests
        .iter()
        .find(|r| r.path == IMAGES_PATH)
        .expect("an images request");
    assert_eq!(key(images).as_deref(), Some(TEST_KEY));
    // Journaled as any nested call: usage under the internal tools' names.
    let usage = within("usage", agent.usage()).await.unwrap();
    assert_eq!(
        usage["tools"]["pi.codemode.models.classify"]["input"], 7,
        "{usage}"
    );
    assert_eq!(
        usage["tools"]["pi.codemode.models.generateImages"]["output"], 5,
        "{usage}"
    );
    // The image reached the model in the codemode result.
    let turns: Vec<_> = requests
        .iter()
        .filter(|r| r.path == "/v1/messages")
        .collect();
    let next: Value = serde_json::from_slice(&turns[1].body).unwrap();
    let mut texts = vec![];
    strings(&next["messages"], &mut texts);
    assert!(texts.iter().any(|s| s == "image/png"), "{next}");
    within("close", agent.close()).await.unwrap();
}

/// Stop while a script's `classify()` waits on the provider ends the turn at once: the call is
/// aborted by its signal, the script's child is killed, no card is left, and the next script
/// runs.
#[tokio::test(flavor = "multi_thread")]
async fn stop_ends_a_model_call_in_flight() {
    let _serial = SERIAL.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let code = format!(
        r#"const [classifier] = await models.getAvailableOfType("classifier");
await models.classify(classifier, {QUESTION});
text("classified");"#
    );
    // The provider sends its headers, then never its body.
    let never = std::sync::Arc::new(tokio::sync::Notify::new());
    let server = models_server(
        &[&codemode_sse(&code), AFTER],
        vec![vec![
            Step::Header("content-type", "application/json".into()),
            Step::Gate(never.clone()),
            Step::End,
        ]],
        vec![],
    )
    .await;
    let agent = start(dir.path(), &server).await;
    let before = codemode_children();
    let submit = agent.submit("classify", "r1", None);
    let stop = async {
        let pid = new_child(&before).await;
        tokio::time::timeout(Duration::from_secs(30), async {
            while !server.requests().iter().any(|r| r.path == CLASSIFY_PATH) {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("the script's classify() reached the provider");
        // Well into the wait for the body.
        tokio::time::sleep(Duration::from_millis(200)).await;
        let stopped = Instant::now();
        agent.debug_call("agent", "debugAbort", "[]").await.unwrap();
        (pid, stopped)
    };
    let (submitted, (pid, stopped)) = tokio::join!(within("submit", submit), stop);
    let took = stopped.elapsed();
    if let Err(e) = submitted {
        assert!(e.to_string().contains("aborted"), "{e}");
    }
    assert!(
        took < Duration::from_secs(2),
        "the turn ended {took:?} after Stop"
    );
    within("the child's death", async {
        while alive(pid) {
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    })
    .await;
    assert!(agent.approvals().pending().unwrap().is_empty());
    within("submit", agent.submit("after", "r2", None))
        .await
        .unwrap();
    let results = tool_results(&agent).await;
    assert!(
        results.last().unwrap().contains("after the stops"),
        "{results:?}"
    );
    assert!(
        !results.iter().any(|r| r.contains("classified")),
        "{results:?}"
    );
    assert_eq!(
        server
            .requests()
            .iter()
            .filter(|r| r.path == CLASSIFY_PATH)
            .count(),
        1
    );
    within("close", agent.close()).await.unwrap();
}

/// A minimal valid reply of non-chat `api` (pi-ai 1.8.0): System One's `answers` by question id with the wire type
/// `noul` for a bool (`system-one-shared.js` L43–89); Decisions' `answers` list by `name`, a bool as a `predicate`
/// (`openai-decisions.js` L97–115); OpenRouter images' `data[].b64_json` with its `media_type`
/// (`openrouter-images.js` L58–90); chat images' `choices[0].message.images[].image_url.url`, a data URL
/// (`openrouter-chat-images.js` L48–92).
fn non_chat_reply(api: &str) -> Value {
    let classifier_usage = json!({ "input_tokens": 7, "output_tokens": 1 });
    match api {
        "typesafe-system-one" => json!({
            "answers": { "q": { "type": "noul", "noul": 0.9 } },
            "usage": classifier_usage,
        }),
        "openai-decisions" => json!({
            "answers": [{ "name": "q", "type": "predicate", "probability": 0.9 }],
            "usage": classifier_usage,
        }),
        "openrouter-images" => json!({ "data": [{ "b64_json": PNG, "media_type": "image/png" }] }),
        "openrouter-chat-images" => json!({
            "id": "gen-mock",
            "choices": [{
                "index": 0,
                "finish_reason": "stop",
                "message": {
                    "role": "assistant",
                    "content": null,
                    "images": [{ "type": "image_url", "image_url": { "url": format!("data:image/png;base64,{PNG}") } }],
                },
            }],
        }),
        other => panic!("no reply for {other}"),
    }
}

/// A script that calls `models.classify()` (a classifier) or `models.generateImages()` (an image model) on `m` of
/// row `provider` and writes `{"stop", "error", "answers", "images"}`; a rejection is caught as `stop: "threw"`.
fn non_chat_script(provider: &str, m: &common::RowModel) -> String {
    let call = match m.kind.as_str() {
        "classifier" => format!("models.classify(m, {QUESTION})"),
        "image" => {
            r#"models.generateImages(m, { input: [{ type: "text", text: "a dot" }] })"#.to_string()
        }
        other => panic!("{}: no codemode call for a {other} model", m.id),
    };
    format!(
        r#"const m = await models.getModelOfType({kind}, {provider}, {id});
let r;
try {{ r = await {call}; }} catch (e) {{ r = {{ stopReason: "threw", errorMessage: e.message }}; }}
text(JSON.stringify({{ stop: r.stopReason, error: r.errorMessage ?? null, answers: r.answers ?? null, images: (r.output ?? []).filter(b => b.type === "image").length }}));"#,
        kind = json!(m.kind),
        provider = json!(provider),
        id = json!(m.id),
    )
}

/// One run of `classify_each_row`: an agent whose default model is the keyed row's, with row `provider` keyed too
/// and both origins rewritten to one mock, runs a script that calls non-chat model `m`; `Err` says what failed.
async fn classify_run(provider: &str, origin: &str, m: &common::RowModel) -> Result<(), String> {
    let path = common::non_chat_path(m).ok_or_else(|| format!("no wire path for {}", m.api))?;
    // The mock's routes are `'static`; one path per run lives for the test run.
    let path: &'static str = Box::leak(path.into_boxed_str());
    let keyed = common::keyed_row().expect("a keyed row carries the chat turn");
    let dir = tempfile::tempdir().unwrap();
    let mut messages = vec![script(&codemode_sse(&non_chat_script(provider, m)))];
    messages.extend((0..4).map(|_| script(HELLO)));
    let server = ScriptedServer::start(vec![
        ("/v1/messages", messages),
        (path, vec![json_reply(non_chat_reply(&m.api))]),
    ])
    .await;
    let mut cfg = test_config(dir.path(), &server.origin());
    cfg.origin_rewrites = [keyed.origin.as_str(), origin]
        .into_iter()
        .map(|o| (o.to_string(), server.origin()))
        .collect();
    store_provider_key(dir.path(), cfg.cipher.clone(), provider, TEST_KEY)
        .map_err(|e| format!("storing the key: {e}"))?;
    let agent = within("start", Agent::start(cfg))
        .await
        .map_err(|e| format!("start: {e}"))?;
    let ran = within("submit", agent.submit("run it", "r1", None)).await;
    let results = tool_results(&agent).await;
    within("close", agent.close())
        .await
        .map_err(|e| format!("close: {e}"))?;
    ran.map_err(|e| format!("turn: {e}"))?;
    let text = results.first().ok_or("no codemode result")?;
    if !text.starts_with(&framed("codemode", "Script completed")) {
        return Err(format!("script: {text}"));
    }
    let seen = script_json(text, "stop");
    if seen["stop"] != "stop" {
        return Err(format!("{}: {}", seen["stop"], seen["error"]));
    }
    let answered = match m.kind.as_str() {
        "classifier" => seen["answers"] == json!({ "q": { "type": "bool", "probability": 0.9 } }),
        _ => seen["images"] == 1,
    };
    if !answered {
        return Err(format!("unexpected result {seen}"));
    }
    // One request on the API's path, the key only in its `authorization: Bearer`; the chat turns carry the keyed
    // row's key, so every other request is checked for the key in the URL or body only.
    let requests = server.requests();
    let on_path: Vec<_> = requests.iter().filter(|r| r.path == path).collect();
    if on_path.len() != 1 {
        return Err(format!("{} requests on {path}", on_path.len()));
    }
    for r in &requests {
        let url = format!("{}?{}", r.path, r.query);
        if url.contains(TEST_KEY) || String::from_utf8_lossy(&r.body).contains(TEST_KEY) {
            return Err(format!("the key in the URL or body of {url}"));
        }
    }
    let carrying: Vec<_> = on_path[0]
        .headers
        .iter()
        .filter(|(_, v)| v.contains(TEST_KEY))
        .collect();
    let bearer = format!("Bearer {TEST_KEY}");
    if carrying.len() != 1 || carrying[0].0 != "authorization" || carrying[0].1 != bearer {
        return Err(format!(
            "the key in {carrying:?}, not `authorization: {bearer}`"
        ));
    }
    // Egress only to the two origins, and to the row's.
    let policy = PolicyStore::open(&dir.path().join("policy/policy.db")).unwrap();
    let audit = policy.audit_tail(100_000).unwrap();
    let egress: BTreeSet<String> = audit
        .iter()
        .filter(|a| a.kind == "Egress")
        .map(|a| a.detail["origin"].as_str().unwrap_or_default().to_string())
        .collect();
    if !egress.contains(origin) || egress.iter().any(|o| o != origin && *o != keyed.origin) {
        return Err(format!("egress to {egress:?}"));
    }
    if let Some(a) = audit
        .iter()
        .find(|a| a.kind == "PlaceholderRefused" || a.kind == "PlaceholderMisuse")
    {
        return Err(format!("audit {}: {}", a.kind, a.detail));
    }
    Ok(())
}

/// Phase 2i Q18: every classifier and image model of the shipped table (`builtin-models.json`'s non-chat entries) runs
/// through codemode against a mock of its API's wire path ([`common::non_chat_path`]): the call resolves with
/// `stopReason: "stop"`, the mock saw one request there with the row's key only in `authorization: Bearer`, and no
/// other origin was reached. Rows are data: nothing here names a provider (C21).
#[tokio::test(flavor = "multi_thread")]
async fn classify_each_row() {
    let _serial = SERIAL.lock().await;
    let mut failed = Vec::new();
    let mut ran = 0;
    for row in common::builtin_rows() {
        for m in common::row_models(&row.id)
            .into_iter()
            .filter(|m| m.kind != "chat")
        {
            let res = classify_run(&row.id, &row.origin, &m).await;
            ran += 1;
            eprintln!(
                "classify {:<44} {:<40} {}",
                format!("{}/{}", row.id, m.api),
                m.id,
                res.as_ref()
                    .map_or_else(|e| format!("FAIL: {e}"), |()| "pass".into())
            );
            if let Err(e) = res {
                failed.push(format!("{}/{}: {e}", row.id, m.api));
            }
        }
    }
    eprintln!("classify_each_row: {ran} runs");
    assert!(ran > 0, "the table ships no classifier or image model");
    assert!(failed.is_empty(), "failed rows:\n{}", failed.join("\n"));
}

/// Review focus 7: a key-only row ([`common::key_only_rows`]) serves codemode. Keyed through the
/// app, a script's `models.getAvailableOfType("classifier", <row id>)` lists the row's classifier
/// ([`common::row_models`]); with its key removed it lists nothing.
#[tokio::test(flavor = "multi_thread")]
async fn key_only_row_classifier_available() {
    let _serial = SERIAL.lock().await;
    for row in common::key_only_rows() {
        let classifiers: Vec<String> = common::row_models(&row.id)
            .into_iter()
            .filter(|m| m.kind == "classifier")
            .map(|m| m.id)
            .collect();
        assert!(!classifiers.is_empty(), "{}: no classifier", row.id);
        let code = format!(
            r#"const listed = await models.getAvailableOfType("classifier", {id});
text(JSON.stringify({{ available: listed.map(m => `${{m.provider}}/${{m.id}}`) }}));"#,
            id = json!(row.id),
        );
        let call = codemode_sse(&code);
        let server = server(&[&call, HELLO, &call]).await;
        let dir = tempfile::tempdir().unwrap();
        let app = App::new(AppConfig::new(
            test_config(dir.path(), &server.origin()),
            RecordingPlatform::new(),
        ));
        assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
        within("key", app.set_provider_key(&row.id, TEST_KEY))
            .await
            .unwrap();
        let available = |n: usize| {
            let app = app.clone();
            async move {
                let results = app_results(&app).await;
                let text = results
                    .get(n)
                    .unwrap_or_else(|| panic!("no result {n}: {results:?}"));
                assert!(
                    text.starts_with(&framed("codemode", "Script completed")),
                    "{text}"
                );
                script_json(text, "available")["available"].clone()
            }
        };
        within("keyed", app.submit_text("list", vec![]))
            .await
            .unwrap();
        let listed = available(0).await;
        for id in &classifiers {
            assert!(
                listed
                    .as_array()
                    .unwrap()
                    .contains(&json!(format!("{}/{id}", row.id))),
                "{}: {id} not in {listed}",
                row.id
            );
        }
        within("remove", app.remove_provider_credential(&row.id))
            .await
            .unwrap();
        within("unkeyed", app.submit_text("list again", vec![]))
            .await
            .unwrap();
        assert_eq!(available(1).await, json!([]), "{}", row.id);
        within("shutdown", app.shutdown()).await.unwrap();
    }
}

// ---- Plan 2c Task 6: codemode's nested calls ask on the card ----
//
// A script's `tools.web_fetch(...)` is a nested call: it goes through the same `beforeTool` gate,
// which parks it (`sleeping`) on its declared request's card, while the `codemode` call keeps
// running, awaiting it (pi-durable 1.8.0 README "Parallel children": "Awaiting `executeTool()`
// normally keeps the caller's process even while the nested call is parked"). A redirect hop is
// asked inside the nested call's host call instead (Task 4), which keeps it `running`. Either
// way the turn waits only on the user, so `submit` returns `Parked` (`isParked`).

/// The page origin, rewritten to a local pages server.
const PAGE: &str = "http://page.test";
/// Another origin, rewritten to its own server.
const OTHER: &str = "http://other.test";

/// An agent on `dir` (with the debug tools) whose `rewrites` origins go to the given servers.
async fn start_pages(
    dir: &Path,
    server: &ScriptedServer,
    rewrites: &[(&str, &ScriptedServer)],
) -> Agent {
    let mut cfg = test_config(dir, &server.origin());
    cfg.debug_tools = true;
    for (origin, to) in rewrites {
        cfg.origin_rewrites.push((origin.to_string(), to.origin()));
    }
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

/// A text page `body`.
fn text_page(body: &str) -> Vec<Step> {
    vec![
        Step::Header("content-type", "text/plain".into()),
        Step::Chunk(body.as_bytes().to_vec()),
        Step::End,
    ]
}

/// A script that fetches each of `urls` with `tools.web_fetch` at once and writes one line per
/// call: `ok <first line>` or `rejected <error>`.
fn fetch_script(urls: &[String]) -> String {
    format!(
        r#"const urls = {};
const settled = await Promise.allSettled(urls.map(url => tools.web_fetch({{ url }})));
for (const s of settled) {{
  if (s.status === "fulfilled") text("ok " + JSON.stringify(s.value));
  else text("rejected " + s.reason.message);
}}"#,
        serde_json::to_string(urls).unwrap()
    )
}

/// The `CapabilityRequired` notices in the Inbox.
fn capability_notices(agent: &Agent) -> usize {
    agent
        .notices()
        .unwrap()
        .iter()
        .filter(|n| n.kind == NoticeKind::CapabilityRequired)
        .count()
}

/// Grants `net:<origin>` always, as the user's "Always" would.
fn allow_always(agent: &Agent, origin: &str) {
    common::set_origin(&agent.grants(), origin, Mode::Allow, GrantScope::Always).unwrap();
}

/// The card fields of a GET of `url` on `origin`.
fn get_fields(url: &str) -> Vec<(String, String)> {
    vec![("url".to_string(), url.to_string())]
}

/// Submits `r1` and expects it to park; returns the pending cards.
async fn submit_parks(agent: &Agent) -> Vec<PendingApproval> {
    let outcome = within("submit", agent.submit("fetch it", "r1", None))
        .await
        .unwrap();
    assert_eq!(outcome, SubmitOutcome::Parked);
    agent.approvals().pending().unwrap()
}

/// Task `id`'s status in the runtime (`debugTaskStatus`).
async fn task_status(agent: &Agent, id: &str) -> String {
    let out = agent
        .debug_call("agent", "debugTaskStatus", &json!([id]).to_string())
        .await
        .unwrap();
    serde_json::from_str(&out).unwrap()
}

/// A script's nested `web_fetch` parks at its gate: `submit` returns `Parked` with the call's one
/// card (the nested call's own task, `sleeping` while the `codemode` call runs); allowing it and
/// resuming runs the fetch, and the script completes with its text.
#[tokio::test(flavor = "multi_thread")]
async fn nested_call_parks_on_card_then_runs() {
    let _serial = SERIAL.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let url = format!("{PAGE}/a");
    let server = server(&[&codemode_sse(&fetch_script(&[url.clone()]))]).await;
    let pages = ScriptedServer::start(vec![("/a", vec![text_page("page a")])]).await;
    let agent = start_pages(dir.path(), &server, &[(PAGE, &pages)]).await;
    let cards = submit_parks(&agent).await;
    assert_eq!(cards.len(), 1, "{cards:?}");
    let card = &cards[0];
    assert_eq!(card.tool, "web_fetch");
    assert_eq!(card_details(&card.request, None), get_fields(&url));
    assert_eq!(task_status(&agent, &card.task_id).await, "sleeping");
    assert!(pages.requests().is_empty(), "fetched before the answer");
    agent
        .approvals()
        .answer(&card.id, ApprovalAnswer::Allow(GrantScope::Once))
        .await
        .unwrap();
    let wake = within("resume", agent.resume()).await.unwrap();
    assert!(!wake.active, "{wake:?}");
    let results = tool_results(&agent).await;
    assert_eq!(results.len(), 1, "{results:?}");
    assert!(
        results[0].starts_with(&framed("codemode", "Script completed")),
        "{}",
        results[0]
    );
    assert!(results[0].contains("ok "), "{}", results[0]);
    assert!(results[0].contains("page a"), "{}", results[0]);
    let details = tool_details(&agent).await;
    assert_eq!(
        calls(&details[0]),
        [("web_fetch".to_string(), "ok".to_string())]
    );
    assert!(agent.approvals().pending().unwrap().is_empty());
    within("close", agent.close()).await.unwrap();
}

/// A deny answer to a nested call's card rejects its promise in the script with the deny's
/// text, which the script catches; nothing is fetched and the script completes.
#[tokio::test(flavor = "multi_thread")]
async fn nested_deny_rejects_in_script() {
    let _serial = SERIAL.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let url = format!("{PAGE}/a");
    let server = server(&[&codemode_sse(&fetch_script(&[url.clone()]))]).await;
    let pages = ScriptedServer::start(vec![("/a", vec![text_page("page a")])]).await;
    let agent = start_pages(dir.path(), &server, &[(PAGE, &pages)]).await;
    let cards = submit_parks(&agent).await;
    assert_eq!(cards.len(), 1, "{cards:?}");
    agent
        .approvals()
        .answer(&cards[0].id, ApprovalAnswer::Deny(GrantScope::Once))
        .await
        .unwrap();
    within("resume", agent.resume()).await.unwrap();
    let results = tool_results(&agent).await;
    assert_eq!(results.len(), 1, "{results:?}");
    let text = &results[0];
    assert!(
        text.starts_with(&framed("codemode", "Script completed")),
        "{text}"
    );
    // Upstream's text for a call its `beforeTool` gate blocked, with the gate's reason.
    assert!(
        text.contains(&format!(
            "rejected Tool call blocked: CapabilityDenied: Denied by the user: read {}",
            common::net(PAGE)
        )),
        "{text}"
    );
    assert!(!text.contains("ok "), "{text}");
    assert!(pages.requests().is_empty());
    let details = tool_details(&agent).await;
    assert_eq!(
        calls(&details[0]),
        [("web_fetch".to_string(), "error".to_string())]
    );
    assert!(agent.approvals().pending().unwrap().is_empty());
    within("close", agent.close()).await.unwrap();
}

/// Three nested calls at once (`Promise.allSettled`) each park on their own card: `submit`
/// returns `Parked` only once all three wait, and each answer runs its own call.
#[tokio::test(flavor = "multi_thread")]
async fn fan_out_nested_calls_each_park() {
    let _serial = SERIAL.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let urls: Vec<String> = ["a", "b", "c"]
        .iter()
        .map(|p| format!("{PAGE}/{p}"))
        .collect();
    let server = server(&[&codemode_sse(&fetch_script(&urls))]).await;
    let pages = ScriptedServer::start(vec![
        ("/a", vec![text_page("page a")]),
        ("/b", vec![text_page("page b")]),
        ("/c", vec![text_page("page c")]),
    ])
    .await;
    let agent = start_pages(dir.path(), &server, &[(PAGE, &pages)]).await;
    let cards = submit_parks(&agent).await;
    assert_eq!(cards.len(), 3, "{cards:?}");
    let mut asked: Vec<String> = cards
        .iter()
        .map(|c| c.request.url().unwrap().to_string())
        .collect();
    asked.sort();
    assert_eq!(asked, urls);
    let tasks: BTreeSet<&str> = cards.iter().map(|c| c.task_id.as_str()).collect();
    assert_eq!(tasks.len(), 3, "one task per nested call: {cards:?}");
    for card in &cards {
        assert_eq!(card.tool, "web_fetch");
        assert_eq!(task_status(&agent, &card.task_id).await, "sleeping");
    }
    for card in &cards {
        agent
            .approvals()
            .answer(&card.id, ApprovalAnswer::Allow(GrantScope::Once))
            .await
            .unwrap();
    }
    within("resume", agent.resume()).await.unwrap();
    let results = tool_results(&agent).await;
    assert_eq!(results.len(), 1, "{results:?}");
    let text = &results[0];
    for body in ["page a", "page b", "page c"] {
        assert!(text.contains(body), "{text}");
    }
    let ok = || ("web_fetch".to_string(), "ok".to_string());
    assert_eq!(calls(&tool_details(&agent).await[0]), [ok(), ok(), ok()]);
    assert!(agent.approvals().pending().unwrap().is_empty());
    within("close", agent.close()).await.unwrap();
}

/// A nested `web_fetch` of a granted page that redirects to another origin asks the hop's card
/// from inside its host call (Task 4): the nested call stays `running`, blocked on the card, and
/// `submit` still returns `Parked` (Task 4 M8 / Task 5 concern 3). The card is the nested call's,
/// not the `codemode` call's; nothing reaches the other origin before the answer.
#[tokio::test(flavor = "multi_thread")]
async fn nested_redirect_hop_asks_under_codemode_row() {
    let _serial = SERIAL.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let url = format!("{PAGE}/a");
    let server = server(&[&codemode_sse(&fetch_script(&[url.clone()]))]).await;
    let pages = ScriptedServer::start(vec![(
        "/a",
        vec![vec![Step::Redirect(302, format!("{OTHER}/x")), Step::End]],
    )])
    .await;
    let other = ScriptedServer::start(vec![("/x", vec![text_page("page x")])]).await;
    let agent = start_pages(dir.path(), &server, &[(PAGE, &pages), (OTHER, &other)]).await;
    allow_always(&agent, PAGE);
    let cards = submit_parks(&agent).await;
    assert_eq!(cards.len(), 1, "{cards:?}");
    let hop = &cards[0];
    assert_eq!(hop.tool, "web_fetch");
    assert_eq!(
        card_details(&hop.request, None),
        get_fields(&format!("{OTHER}/x"))
    );
    // The host call waits on the card: the nested call is running, not parked.
    assert_eq!(task_status(&agent, &hop.task_id).await, "running");
    assert_eq!(
        agent.approvals().waiting_tasks(),
        vec![hop.task_id.clone()],
        "only the nested call waits"
    );
    assert_eq!(pages.requests().len(), 1);
    assert!(other.requests().is_empty(), "the hop ran before its answer");
    agent
        .approvals()
        .answer(&hop.id, ApprovalAnswer::Allow(GrantScope::Once))
        .await
        .unwrap();
    within("resume", agent.resume()).await.unwrap();
    let results = tool_results(&agent).await;
    assert_eq!(
        results.len(),
        1,
        "the only top-level result is the script's: {results:?}"
    );
    assert!(results[0].contains("page x"), "{}", results[0]);
    assert_eq!(
        calls(&tool_details(&agent).await[0]),
        [("web_fetch".to_string(), "ok".to_string())]
    );
    assert_eq!(other.requests().len(), 1);
    assert!(agent.approvals().pending().unwrap().is_empty());
    within("close", agent.close()).await.unwrap();
}

/// Neither a nested call's gate card nor its hop's card adds an Inbox notice: a live call asks
/// on the card (plan 2c "Scope decisions": nested calls ask on the card).
#[tokio::test(flavor = "multi_thread")]
async fn nested_call_adds_no_notice() {
    let _serial = SERIAL.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let url = format!("{PAGE}/a");
    let server = server(&[&codemode_sse(&fetch_script(&[url.clone()]))]).await;
    let pages = ScriptedServer::start(vec![(
        "/a",
        vec![vec![Step::Redirect(302, format!("{OTHER}/x")), Step::End]],
    )])
    .await;
    let other = ScriptedServer::start(vec![("/x", vec![text_page("page x")])]).await;
    let agent = start_pages(dir.path(), &server, &[(PAGE, &pages), (OTHER, &other)]).await;
    // The gate's card.
    let cards = submit_parks(&agent).await;
    assert_eq!(cards.len(), 1, "{cards:?}");
    assert_eq!(card_details(&cards[0].request, None), get_fields(&url));
    agent
        .approvals()
        .answer(&cards[0].id, ApprovalAnswer::Allow(GrantScope::Once))
        .await
        .unwrap();
    // The hop's card, asked while the resumed call runs: the resume returns once the hop waits
    // on it, waiting on the user (plan 2c Task 7); denied.
    {
        let wake = within("resume", agent.resume()).await.unwrap();
        assert!(wake.waiting_on_user && !wake.active, "{wake:?}");
        let hop = agent.approvals().pending().unwrap();
        assert_eq!(hop.len(), 1, "{hop:?}");
        let hop = &hop[0];
        assert_eq!(
            card_details(&hop.request, None),
            get_fields(&format!("{OTHER}/x"))
        );
        agent
            .approvals()
            .answer(&hop.id, ApprovalAnswer::Deny(GrantScope::Once))
            .await
            .unwrap();
        within("resume", agent.resume()).await.unwrap();
    }
    let results = tool_results(&agent).await;
    assert!(
        results[0].contains("rejected CapabilityDenied"),
        "{}",
        results[0]
    );
    assert!(other.requests().is_empty());
    assert_eq!(capability_notices(&agent), 0);
    assert!(
        agent.notices().unwrap().is_empty(),
        "{:?}",
        agent.notices().unwrap()
    );
    within("close", agent.close()).await.unwrap();
}

// ---- Plan 2c Task 7: waiting on the user counts as idle, with a clean suspend ----
//
// While a script only awaits a nested call parked on its card, the runtime reports its wake
// inactive (`runtime-js/src/wake.ts`), so the plan stops the service and the awake cap never
// runs. With no UI attached, `App` closes the agent cleanly at once, which
// Durable counts as no restart (pi-durable 1.8.0 `dist/harness/scheduler.js` L389), so the
// codemode call survives any number of kills (`restartLimit`, L262–264) and reruns once the user
// answers.

/// An `App` on `dir` with the debug tools, `PAGE` going to `pages`, re-checking its wait every
/// 200 ms.
fn waiting_app(
    dir: &Path,
    server: &ScriptedServer,
    pages: &ScriptedServer,
) -> (Arc<App>, Arc<RecordingPlatform>) {
    waiting_app_with(dir, server, pages, Some(200))
}

/// [`waiting_app`] re-checking every `recheck_ms` (`None`: the shipped 15 s).
fn waiting_app_with(
    dir: &Path,
    server: &ScriptedServer,
    pages: &ScriptedServer,
    recheck_ms: Option<u32>,
) -> (Arc<App>, Arc<RecordingPlatform>) {
    waiting_app_timeout(dir, server, pages, recheck_ms, None)
}

/// [`waiting_app_with`] giving up a close's fresh wake report after `report_timeout` (`None`: the
/// shipped 3 s).
fn waiting_app_timeout(
    dir: &Path,
    server: &ScriptedServer,
    pages: &ScriptedServer,
    recheck_ms: Option<u32>,
    report_timeout: Option<Duration>,
) -> (Arc<App>, Arc<RecordingPlatform>) {
    let mut cfg = test_config(dir, &server.origin());
    cfg.debug_tools = true;
    cfg.origin_rewrites.push((PAGE.into(), pages.origin()));
    cfg.debug_wake_recheck_ms = recheck_ms;
    let platform = RecordingPlatform::new();
    let mut app_cfg = AppConfig::new(cfg, platform.clone());
    app_cfg.debug_suspend_report_timeout = report_timeout;
    (App::new(app_cfg), platform)
}

/// The script of the Task 7 tests: one nested `web_fetch` of `PAGE/a`.
fn one_fetch() -> String {
    codemode_sse(&fetch_script(&[format!("{PAGE}/a")]))
}

/// `/v1/messages` answers the one-fetch script, then (after `stall`) hello, any number of times.
async fn one_fetch_server(stall: Duration) -> ScriptedServer {
    let hello = || {
        let mut steps = vec![Step::Sleep(stall)];
        steps.extend(script(HELLO));
        steps
    };
    let mut scripts = vec![script(&one_fetch())];
    scripts.extend((0..4).map(|_| hello()));
    ScriptedServer::start(vec![("/v1/messages", scripts)]).await
}

/// Starts `app`, submits the turn and expects `Parked` on the nested call's one card.
async fn app_submit_parks(app: &Arc<App>) -> PendingApproval {
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    let outcome = within("submit", app.submit("fetch it", "r1"))
        .await
        .unwrap();
    assert_eq!(outcome, SubmitOutcome::Parked);
    let cards = app.pending_approvals().await.unwrap();
    assert_eq!(cards.len(), 1, "{cards:?}");
    cards.into_iter().next().unwrap()
}

/// Waits (at most `limit`) until `app` closed its agent for waiting on the user and then
/// applied the plan (the service stops only after the close has returned).
async fn suspended_within(app: &App, limit: Duration) {
    tokio::time::timeout(limit, async {
        while !app.debug_suspended() || app.last_plan().is_none_or(|p| p.service) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("not suspended within {limit:?}"));
}

/// The text of every tool result, through the app's running agent.
async fn app_results(app: &App) -> Vec<String> {
    app.with_agent(async |a| tool_results(a).await)
        .await
        .unwrap()
}

/// Waits until the one tool result is the completed script, and returns it.
async fn script_completed(app: &App) -> String {
    within("the script completes", async {
        loop {
            if let Ok(results) = app.with_agent(async |a| tool_results(a).await).await {
                if let Some(r) = results
                    .iter()
                    .find(|r| r.starts_with(&framed("codemode", "Script completed")))
                {
                    return r.clone();
                }
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
}

/// A broker over the data directory's `policy.db`, as an offline CLI opens it.
fn offline_broker(dir: &Path) -> Arc<Broker> {
    let store = PolicyStore::open(&dir.join("policy/policy.db")).unwrap();
    let defaults = Defaults {
        model_providers: std::sync::RwLock::new(Arc::new(vec!["anthropic".into()])),
        ..Defaults::default()
    };
    Broker::new(store, defaults, Arc::new(SystemClock))
}

/// A script waiting only on a nested call's card counts as idle, and with no UI `App` closes the
/// agent at once (plan 2c Task 11 fix round 1, owner ruling: no waiting window). The service and
/// wakelock are kept until that close has finished: every time the plan is seen without the
/// service, the agent is already suspended, so Android's cached-apps freezer (about 10 s after the
/// service stops) cannot land mid-close. The awake cap adds no `AwakePaused`. `Allow once` reopens
/// the agent, the plan is active again, and the script completes with no restart counted. Shipped
/// timings: a nested park changes no `Wake`, so the gate's park triggers the re-check (the 15 s
/// poll is only the backstop).
#[tokio::test(flavor = "multi_thread")]
async fn codemode_waiting_on_card_suspends_before_the_service_stops() {
    let _serial = SERIAL.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let server = one_fetch_server(Duration::from_millis(1500)).await;
    let pages = ScriptedServer::start(vec![("/a", vec![text_page("page a")])]).await;
    let (app, platform) = waiting_app_with(dir.path(), &server, &pages, None);
    let card = app_submit_parks(&app).await;
    assert_eq!(card.tool, "web_fetch");
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            // The plan first, then the count: the count goes up once the close has returned, and
            // the plan may drop the service only after that.
            let off = app.last_plan().is_some_and(|p| !p.service);
            let closed = app.debug_suspend_closes() > 0;
            assert!(
                !off || closed,
                "the service stopped before the agent was closed"
            );
            if off {
                return;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("suspended and the service stopped within 5 s of the card");
    assert_eq!(app.last_plan(), Some(WakePlan::OFF));
    assert_eq!(app.status(), AppStatus::Running);
    assert!(matches!(
        app.with_agent(async |_| ()).await,
        Err(AppError::NotRunning(_))
    ));
    assert_eq!(
        offline_broker(dir.path()).pending().unwrap(),
        vec![card.clone()]
    );
    assert!(platform.awake_paused.lock().unwrap().is_empty());

    let before = platform.plans.lock().unwrap().len();
    within(
        "answer",
        app.answer_approval(&card.id.0, ApprovalAnswer::Allow(GrantScope::Once)),
    )
    .await
    .unwrap();
    assert!(!app.debug_suspended(), "the answer reopened the agent");
    let text = script_completed(&app).await;
    assert!(text.contains("page a"), "{text}");
    let after: Vec<WakePlan> = platform.plans.lock().unwrap()[before..].to_vec();
    assert!(
        after.iter().any(|p| p.service),
        "active again after the answer: {after:?}"
    );
    let restarts = app.with_agent(async |a| a.restart_count().await).await;
    assert_eq!(restarts.unwrap().unwrap(), 0);
    let awake_notices = app
        .with_agent(async |a| {
            a.notices()
                .unwrap()
                .iter()
                .filter(|n| n.kind == NoticeKind::AwakePaused)
                .count()
        })
        .await
        .unwrap();
    assert_eq!(awake_notices, 0);
    within("idle", async {
        while app.last_plan() != Some(WakePlan::OFF) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    assert_eq!(pages.requests().len(), 1);
    within("shutdown", app.shutdown()).await.unwrap();
}

/// A plan applied while the close for waiting on the user is still under way (here an alarm,
/// as also the fresh report's wake change or any kick) keeps the service and the wakelock: the
/// service stops only after [`pidroid_core::agent::Agent::close`] has returned (re-review of
/// Task 11 fix round 1). The close is held open by a test gate, as a slow close would be.
#[tokio::test(flavor = "multi_thread")]
async fn plan_applied_mid_close_keeps_the_service() {
    let _serial = SERIAL.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let server = one_fetch_server(Duration::from_millis(1500)).await;
    let pages = ScriptedServer::start(vec![("/a", vec![text_page("page a")])]).await;
    let mut cfg = test_config(dir.path(), &server.origin());
    cfg.debug_tools = true;
    cfg.origin_rewrites.push((PAGE.into(), pages.origin()));
    let platform = RecordingPlatform::new();
    let gate = Arc::new(tokio::sync::Notify::new());
    let mut app_cfg = AppConfig::new(cfg, platform.clone());
    app_cfg.debug_close_gate = Some(gate.clone());
    let app = App::new(app_cfg);
    let card = app_submit_parks(&app).await;
    assert_eq!(card.tool, "web_fetch");
    within("the close starts", async {
        while !app.debug_suspended() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await;
    assert_eq!(app.debug_suspend_closes(), 0);
    let held = app.last_plan().expect("a plan was applied");
    assert!(
        held.service,
        "the service runs while the close is under way"
    );
    let before = platform.plans.lock().unwrap().len();
    // Plans applied mid-close: the alarm spawns one (and a wake that reopens after the close).
    app.alarm();
    let watch_until = tokio::time::Instant::now() + Duration::from_millis(500);
    while tokio::time::Instant::now() < watch_until {
        let applied: Vec<WakePlan> = platform.plans.lock().unwrap()[before..].to_vec();
        assert!(
            applied.iter().all(|p| p.service),
            "a plan without the service was applied mid-close: {applied:?}"
        );
        assert_eq!(app.last_plan(), Some(held));
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    gate.notify_one();
    within("the close returns", async {
        while app.debug_suspend_closes() == 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await;
    // The alarm's wake reopens the agent once the close has returned; it may close again.
    gate.notify_one();
    within("shutdown", app.shutdown()).await.unwrap();
}

/// A close for waiting on the user that panics (a test hook, before
/// [`pidroid_core::agent::Agent::close`]) still lets the plan apply afterwards: the plan
/// stops the service, and so does the one a later `shutdown` (a user Stop) applies (re-review 2
/// of Task 11).
#[tokio::test(flavor = "multi_thread")]
async fn panicked_close_still_lets_the_plan_apply() {
    let _serial = SERIAL.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let server = one_fetch_server(Duration::from_millis(1500)).await;
    let pages = ScriptedServer::start(vec![("/a", vec![text_page("page a")])]).await;
    let (app, _platform) = waiting_app(dir.path(), &server, &pages);
    app.debug_panic_next_close();
    let card = app_submit_parks(&app).await;
    assert_eq!(card.tool, "web_fetch");
    within(
        "the plan stops the service after the panicked close",
        async {
            while !app.debug_suspended() || app.last_plan().is_none_or(|p| p.service) {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        },
    )
    .await;
    assert_eq!(app.debug_suspend_closes(), 0, "the close never returned");
    within("shutdown", app.shutdown()).await.unwrap();
    assert_eq!(app.status(), AppStatus::Paused);
    assert_eq!(app.last_plan(), Some(WakePlan::OFF));
}

/// Fresh reports the close for waiting on the user cannot get (the runtime fails them, say with
/// `Terminal` after a failed storage recovery) are tried a bounded number of times
/// (`SUSPEND_REPORT_TRIES`, 5), then the close is given up and the normal plan applies: the
/// service stops without a close, instead of the last plan holding the service and the wakelock
/// for good (final review M1). The card stays pending and the agent keeps running.
#[tokio::test(flavor = "multi_thread")]
async fn failing_wake_report_gives_up_the_close() {
    const FAULTS: u32 = 1000;
    const TRIES: u32 = 5;
    let _serial = SERIAL.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let server = one_fetch_server(Duration::ZERO).await;
    let pages = ScriptedServer::start(vec![("/a", vec![text_page("page a")])]).await;
    let (app, _platform) = waiting_app(dir.path(), &server, &pages);
    app.debug_fail_next_wake_reports(FAULTS);
    let card = app_submit_parks(&app).await;
    within("the close tries its reports", async {
        while app.debug_wake_report_failures_left() > FAULTS - TRIES {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    within("the plan stops the service", async {
        while app.last_plan().is_none_or(|p| p.service) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    // No more tries while nothing changes.
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(app.debug_wake_report_failures_left(), FAULTS - TRIES);
    assert!(app.last_plan().is_some_and(|p| !p.service));
    assert!(!app.debug_suspended());
    assert_eq!(app.debug_suspend_closes(), 0);
    assert_eq!(app.pending_approvals().await.unwrap(), vec![card]);
    within("shutdown", app.shutdown()).await.unwrap();
}

/// A fresh report that never resolves is given up after `SUSPEND_REPORT_TIMEOUT` (3 s in the
/// shipped build, 500 ms here through `debug_suspend_report_timeout`): the
/// close is not made, `boot_lock` is released (an answer is served) and the normal plan applies
/// (final review M1).
#[tokio::test(flavor = "multi_thread")]
async fn hanging_wake_report_times_out() {
    let _serial = SERIAL.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let server = one_fetch_server(Duration::ZERO).await;
    let pages = ScriptedServer::start(vec![("/a", vec![text_page("page a")])]).await;
    let (app, _platform) = waiting_app_timeout(
        dir.path(),
        &server,
        &pages,
        Some(200),
        Some(Duration::from_millis(500)),
    );
    app.debug_hang_next_wake_report();
    let card = app_submit_parks(&app).await;
    let t0 = Instant::now();
    tokio::time::timeout(Duration::from_secs(10), async {
        while app.last_plan().is_none_or(|p| p.service) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the plan stops the service within 10 s of the hang");
    assert!(t0.elapsed() < Duration::from_secs(5), "{:?}", t0.elapsed());
    assert!(!app.debug_suspended());
    assert_eq!(app.debug_suspend_closes(), 0);
    within(
        "answer",
        app.answer_approval(&card.id.0, ApprovalAnswer::Allow(GrantScope::Once)),
    )
    .await
    .unwrap();
    let text = script_completed(&app).await;
    assert!(text.contains("page a"), "{text}");
    within("shutdown", app.shutdown()).await.unwrap();
}

/// UI calls other than submit and answer reopen an agent closed for waiting on the user, as
/// those do (final review I1): with no UI attached, the suspended agent serves
/// `open_conversation` and `grants()` instead of failing them with `NotRunning`. Each reopen
/// wakes the agent, which waits on the same card and is closed again.
#[tokio::test(flavor = "multi_thread")]
async fn ui_calls_reopen_a_suspended_agent() {
    let _serial = SERIAL.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let server = one_fetch_server(Duration::ZERO).await;
    let pages = ScriptedServer::start(vec![("/a", vec![text_page("page a")])]).await;
    let (app, _platform) = waiting_app(dir.path(), &server, &pages);
    let card = app_submit_parks(&app).await;
    let conversation = app
        .selected_conversation()
        .expect("a conversation is shown");
    suspended_within(&app, Duration::from_secs(20)).await;
    assert_eq!(app.status(), AppStatus::Running);
    let closes = app.debug_suspend_closes();

    within("open_conversation", app.open_conversation(&conversation))
        .await
        .expect("open_conversation reopens the suspended agent");
    suspended_within(&app, Duration::from_secs(20)).await;
    within("grants", app.grants())
        .await
        .expect("grants() reopens the suspended agent");
    within("closed again", async {
        while app.debug_suspend_closes() < closes + 2 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    assert_eq!(
        offline_broker(dir.path()).pending().unwrap(),
        vec![card.clone()]
    );
    within("shutdown", app.shutdown()).await.unwrap();
}

/// Waiting on the user with no UI, `App` closes the agent cleanly (the plan stays off and the
/// card stays pending). Killed while closed, answered while stopped and started again: no
/// restart is counted, and the answer reopens the work, which completes (preflight F16: the
/// replay itself is Task 9's).
#[tokio::test(flavor = "multi_thread")]
async fn waiting_idle_then_killed_resumes_after_answer() {
    let _serial = SERIAL.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let server = one_fetch_server(Duration::ZERO).await;
    let pages = ScriptedServer::start(vec![("/a", vec![text_page("page a")])]).await;
    let (app, _platform) = waiting_app(dir.path(), &server, &pages);
    let card = app_submit_parks(&app).await;
    suspended_within(&app, Duration::from_secs(20)).await;
    assert_eq!(app.status(), AppStatus::Running);
    assert_eq!(app.last_plan(), Some(WakePlan::OFF));
    assert!(matches!(
        app.with_agent(async |_| ()).await,
        Err(AppError::NotRunning(_))
    ));
    assert_eq!(
        offline_broker(dir.path()).pending().unwrap(),
        vec![card.clone()]
    );
    // Killed: nothing more runs in this process.
    drop(app);
    ApprovalChannel::offline(offline_broker(dir.path()))
        .answer(&card.id, ApprovalAnswer::Allow(GrantScope::Once))
        .await
        .unwrap();

    let (app, _platform) = waiting_app(dir.path(), &server, &pages);
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    let restarts = app.with_agent(async |a| a.restart_count().await).await;
    assert_eq!(
        restarts.unwrap().unwrap(),
        0,
        "the clean close counted no restart"
    );
    let text = script_completed(&app).await;
    assert!(text.contains("ok ") && text.contains("page a"), "{text}");
    assert_eq!(pages.requests().len(), 1);
    assert!(offline_broker(dir.path()).pending().unwrap().is_empty());
    within("shutdown", app.shutdown()).await.unwrap();
}

/// With no UI, the agent is suspended, then the process killed and booted 12 times (more than
/// `restartLimit`, 10) without an answer: each boot reruns the codemode call, which waits on the
/// same card and is suspended again, so no kill finds it `running`. An answer (from the
/// notification, which reopens the suspended agent) then completes the script: no
/// `restart_limit` ending, no restart counted.
#[tokio::test(flavor = "multi_thread")]
async fn waiting_survives_more_kills_than_restart_limit() {
    let _serial = SERIAL.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let server = one_fetch_server(Duration::ZERO).await;
    let pages = ScriptedServer::start(vec![("/a", vec![text_page("page a")])]).await;
    let (app, _platform) = waiting_app(dir.path(), &server, &pages);
    let card = app_submit_parks(&app).await;
    suspended_within(&app, Duration::from_secs(20)).await;
    drop(app);
    for boot in 0..12 {
        let (app, _platform) = waiting_app(dir.path(), &server, &pages);
        assert_eq!(
            within("start", app.start(false)).await,
            AppStatus::Running,
            "boot {boot}"
        );
        suspended_within(&app, Duration::from_secs(20)).await;
        assert_eq!(
            offline_broker(dir.path()).pending().unwrap(),
            vec![card.clone()],
            "boot {boot}: one card, still pending"
        );
        drop(app);
    }

    let (app, _platform) = waiting_app(dir.path(), &server, &pages);
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    suspended_within(&app, Duration::from_secs(20)).await;
    within(
        "answer",
        app.answer_approval(&card.id.0, ApprovalAnswer::Allow(GrantScope::Once)),
    )
    .await
    .unwrap();
    assert!(!app.debug_suspended(), "the answer reopened the agent");
    let restarts = app.with_agent(async |a| a.restart_count().await).await;
    assert_eq!(restarts.unwrap().unwrap(), 0);
    let text = script_completed(&app).await;
    assert!(text.contains("ok ") && text.contains("page a"), "{text}");
    let results = app_results(&app).await;
    assert_eq!(results.len(), 1, "no restart_limit ending: {results:?}");
    assert_eq!(pages.requests().len(), 1);
    within("shutdown", app.shutdown()).await.unwrap();
}

// ---- Plan 2c Task 9: the desktop entry criterion (spec §7.8) ----
//
// A script replays correctly after a kill, and the agent stays responsive while a script runs.
// A kill is a drop of the agent with no close: Durable finds the `codemode` call `running` at the
// next open, counts a restart and reruns it (`replay: "safe"`, pi-durable 1.8.0
// `dist/codemode/codemode.js` L73). The rerun runs the script from the start in a fresh child
// and replays the journal: a journaled call's result is delivered again, not run again
// (`onCall`/`deliverReplayed`, L458–513). The determinism layer makes the replayed script take
// the same path, so its calls match the journal's (`diverge`, pi-durable 1.8.0 `codemode.js` L330).

/// An agent config on `dir` with the debug tools, `PAGE` going to `pages` when given, and
/// codemode's interrupt budget `budget` (`None`: the shipped one).
fn kill_config(
    dir: &Path,
    server: &ScriptedServer,
    pages: Option<&ScriptedServer>,
    budget: Option<u64>,
) -> AgentConfig {
    let mut cfg = test_config(dir, &server.origin());
    cfg.debug_tools = true;
    if let Some(pages) = pages {
        cfg.origin_rewrites.push((PAGE.into(), pages.origin()));
    }
    cfg.codemode_budget = budget;
    // These runs are about kills and resumes, not the compute limit. It is counted in wall time, and
    // the script's native loop takes several times as long on a loaded host.
    cfg.debug_codemode_compute_ms = Some(120_000);
    cfg
}

/// Starts an agent on `cfg` once the previous one's lock is released.
async fn boot(cfg: &AgentConfig) -> Agent {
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

/// Lines in `debug_count`'s file: how often it ran.
fn count_lines(dir: &Path) -> usize {
    std::fs::read_to_string(host_path(dir, "/workspace/debug-count.txt"))
        .map_or(0, |f| f.lines().count())
}

/// Waits (at most 60 s) until `cond` holds.
async fn until(what: &str, cond: impl Fn() -> bool) {
    within(what, async {
        while !cond() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
}

/// Resumes the restarted agent and returns its one tool result, the script's.
async fn resumed_result(agent: &Agent) -> String {
    within("resume", agent.resume()).await.unwrap();
    let results = tool_results(agent).await;
    assert_eq!(results.len(), 1, "{results:?}");
    results[0].clone()
}

/// Drives `submit` until `ready` holds, then drops it unfinished; the caller then kills the
/// agent (a drop, no close).
async fn submit_until<T: std::fmt::Debug>(
    submit: impl std::future::Future<Output = T>,
    what: &str,
    ready: impl Fn() -> bool,
) {
    tokio::select! {
        out = within("submit", submit) => panic!("the turn ended before the kill: {out:?}"),
        () = until(what, ready) => {}
    }
}

/// The entry criterion: killed while the script's `write` is parked on its card, answered
/// `Allow once` while stopped, and started again, the script replays: `debug_count` is not run
/// again (its journaled result is delivered), the `write` runs once on the stored answer, and the
/// script completes. (Task 7's `waiting_idle_then_killed_resumes_after_answer` covers the clean
/// suspend; this one asserts the replay, preflight F16.)
#[tokio::test(flavor = "multi_thread")]
async fn kill_while_parked_replays_after_answer() {
    let _serial = SERIAL.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let code = r#"const n = await tools.debug_count({}); await tools.write({path:"/files/r.md", content: String(n)}); return [n, Math.random(), Date.now()]"#;
    let server = server(&[&codemode_sse(code)]).await;
    let cfg = kill_config(dir.path(), &server, None, None);
    let agent = boot(&cfg).await;
    let cards = submit_parks(&agent).await;
    assert_eq!(cards.len(), 1, "{cards:?}");
    let card = cards[0].clone();
    assert_eq!(card.tool, "write");
    assert_eq!(card.request.to_string(), "write /fs/files/r.md");
    assert_eq!(task_status(&agent, &card.task_id).await, "sleeping");
    assert_eq!(count_lines(dir.path()), 1);
    // Killed while parked.
    drop(agent);
    ApprovalChannel::offline(offline_broker(dir.path()))
        .answer(&card.id, ApprovalAnswer::Allow(GrantScope::Once))
        .await
        .unwrap();

    let agent = boot(&cfg).await;
    let text = resumed_result(&agent).await;
    assert!(
        text.starts_with(&framed("codemode", "Script completed")),
        "{text}"
    );
    assert!(!text.contains("different path"), "{text}");
    assert_eq!(count_lines(dir.path()), 1, "debug_count ran again");
    assert_eq!(
        std::fs::read_to_string(host_path(dir.path(), "/files/r.md")).unwrap(),
        "1"
    );
    assert!(agent.approvals().pending().unwrap().is_empty());
    assert!(offline_broker(dir.path()).undelivered().unwrap().is_empty());
    within("close", agent.close()).await.unwrap();
}

/// A page whose first request hangs (headers never sent) and whose second gets `body`.
async fn hanging_once(body: &str) -> ScriptedServer {
    let never = Arc::new(tokio::sync::Notify::new());
    ScriptedServer::start(vec![(
        "/a",
        vec![vec![Step::Gate(never), Step::End], text_page(body)],
    )])
    .await
}

/// Killed while the script's second call (a `web_fetch`) is in flight, the restarted script
/// replays the finished `debug_count` from the journal and reruns only the call that was cut
/// off.
#[tokio::test(flavor = "multi_thread")]
async fn kill_mid_call_does_not_rerun_finished_calls() {
    let _serial = SERIAL.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let code = format!(
        r#"const n = await tools.debug_count({{}}); const page = await tools.web_fetch({{ url: "{PAGE}/a" }}); text("count " + n + " " + JSON.stringify(page));"#
    );
    let server = server(&[&codemode_sse(&code)]).await;
    let pages = hanging_once("page a").await;
    let cfg = kill_config(dir.path(), &server, Some(&pages), None);
    let agent = boot(&cfg).await;
    allow_always(&agent, PAGE);
    submit_until(
        agent.submit("run it", "r1", None),
        "the fetch in flight",
        || !pages.requests().is_empty(),
    )
    .await;
    drop(agent);
    assert_eq!(count_lines(dir.path()), 1);

    let agent = boot(&cfg).await;
    let text = resumed_result(&agent).await;
    assert!(
        text.starts_with(&framed("codemode", "Script completed")),
        "{text}"
    );
    assert!(
        text.contains("count 1 ") && text.contains("page a"),
        "{text}"
    );
    assert_eq!(count_lines(dir.path()), 1, "debug_count ran again");
    assert_eq!(pages.requests().len(), 2, "the cut-off fetch ran again");
    let ok = |n: &str| (n.to_string(), "ok".to_string());
    assert_eq!(
        calls(&tool_details(&agent).await[0]),
        [ok("debug_count"), ok("web_fetch")]
    );
    within("close", agent.close()).await.unwrap();
}

/// The replayed script sees the clock and `Math.random` of its first run: the two `write`s it
/// made before the kill carry them, and a replayed call with other arguments would end the
/// script as a divergence. The values it returns after the restart equal the files' contents.
#[tokio::test(flavor = "multi_thread")]
async fn replay_keeps_clock_and_randomness() {
    let _serial = SERIAL.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let code = format!(
        r#"const first = [Math.random(), Date.now()];
await tools.write({{ path: "/workspace/first.json", content: JSON.stringify(first) }});
await tools.debug_count({{}});
const second = [Math.random(), Date.now()];
await tools.write({{ path: "/workspace/second.json", content: JSON.stringify(second) }});
await tools.web_fetch({{ url: "{PAGE}/a" }});
text(JSON.stringify({{ first, second }}));"#
    );
    let server = server(&[&codemode_sse(&code)]).await;
    let pages = hanging_once("page a").await;
    let cfg = kill_config(dir.path(), &server, Some(&pages), None);
    let agent = boot(&cfg).await;
    allow_always(&agent, PAGE);
    submit_until(
        agent.submit("run it", "r1", None),
        "the fetch in flight",
        || !pages.requests().is_empty(),
    )
    .await;
    drop(agent);
    let read = |p: &str| -> Value {
        serde_json::from_str(&std::fs::read_to_string(host_path(dir.path(), p)).unwrap()).unwrap()
    };
    let (first, second) = (
        read("/workspace/first.json"),
        read("/workspace/second.json"),
    );
    assert_ne!(first[0], second[0], "seeded, not constant");

    let agent = boot(&cfg).await;
    let text = resumed_result(&agent).await;
    assert!(
        text.starts_with(&framed("codemode", "Script completed")),
        "{text}"
    );
    assert!(!text.contains("different path"), "{text}");
    let seen = script_json(&text, "first");
    assert_eq!(seen, json!({ "first": first, "second": second }));
    assert_eq!(read("/workspace/first.json"), first);
    assert_eq!(count_lines(dir.path()), 1);
    within("close", agent.close()).await.unwrap();
}

/// A script that waits on nothing but a nested call parked on its card is set aside with its
/// VM ended; Stop then cancels the card (nothing left to deliver), starts no child and adds no
/// Inbox notice.
#[tokio::test(flavor = "multi_thread")]
async fn stop_while_nested_parked_cancels_card() {
    let _serial = SERIAL.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let code = r#"await tools.write({path:"/files/r.md", content: "x"}); return "written""#;
    let server = server(&[&codemode_sse(code)]).await;
    let cfg = kill_config(dir.path(), &server, None, None);
    let agent = boot(&cfg).await;
    let cards = submit_parks(&agent).await;
    assert_eq!(cards.len(), 1, "{cards:?}");
    assert_eq!(cards[0].tool, "write");
    within("the script's VM ends", async {
        while !codemode_children().is_empty() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    assert!(agent.notices().unwrap().is_empty());

    agent.debug_call("agent", "debugAbort", "[]").await.unwrap();
    within("resume", agent.resume()).await.unwrap();
    assert!(agent.approvals().pending().unwrap().is_empty());
    assert!(offline_broker(dir.path()).undelivered().unwrap().is_empty());
    assert!(codemode_children().is_empty());
    assert!(
        agent.notices().unwrap().is_empty(),
        "{:?}",
        agent.notices().unwrap()
    );
    assert!(!host_path(dir.path(), "/files/r.md").exists());
    within("close", agent.close()).await.unwrap();
}

/// The compute limit [`responsive_while`] runs under.
const RESPONSIVE_COMPUTE_MS: u64 = 4_000;

/// While a script spins (`code`), another conversation's turn settles and `App::status()`
/// answers at once, 20 times; returns the script's result.
async fn responsive_while(code: &str, compute_ms: Option<u64>) -> String {
    let dir = tempfile::tempdir().unwrap();
    let server = server(&[&codemode_sse(code)]).await;
    let mut cfg = kill_config(dir.path(), &server, None, None);
    // The native half ends only at the compute limit: shorter than the shipped 10 s, but long
    // enough for B's turn and the 20 status checks while the script still runs. The JS half ends
    // at the interrupt budget and keeps the shipped limit.
    cfg.debug_codemode_compute_ms = compute_ms;
    let app = App::new(AppConfig::new(cfg, RecordingPlatform::new()));
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    let before = codemode_children();
    let a = tokio::spawn({
        let app = app.clone();
        async move { app.submit("spin", "rA").await }
    });
    let child = new_child(&before).await;
    tokio::time::sleep(Duration::from_millis(300)).await;

    // B: a turn in another conversation.
    let started = Instant::now();
    let b = within(
        "B's turn",
        app.with_agent(async |agent| {
            let c = agent.create_conversation(None).await.unwrap();
            agent.submit("hello", "rB", Some(&c)).await
        }),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(b, SubmitOutcome::Answered);
    let took = started.elapsed();
    for i in 0..20 {
        let asked = Instant::now();
        assert_eq!(app.status(), AppStatus::Running);
        let took = asked.elapsed();
        assert!(
            took < Duration::from_millis(200),
            "status {i} took {took:?}"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(alive(child), "B settled {took:?} in, while the script ran");

    within("A's turn", a).await.unwrap().unwrap();
    let results = app_results(&app).await;
    assert_eq!(results.len(), 1, "{results:?}");
    within("shutdown", app.shutdown()).await.unwrap();
    results[0].clone()
}

/// The agent stays responsive while a script spins in JS (`for(;;){}`, ended by its interrupt
/// budget) and while it spins in native code (`indexOf` over 4 MiB, which polls for interrupts
/// too rarely for the budget: it ends at the compute limit, by the child's kill).
#[tokio::test(flavor = "multi_thread")]
async fn agent_stays_responsive_while_script_spins() {
    let _serial = SERIAL.lock().await;
    let js = responsive_while("for(;;){}", None).await;
    assert!(
        js.contains(&pidroid_core::codemode::budget_timeout_message(
            pidroid_core::codemode::wire::CODEMODE_INTERRUPT_BUDGET
        )),
        "{js}"
    );
    let native = responsive_while(
        r#"const s = "a".repeat(4 << 20); for(;;) s.indexOf("x");"#,
        Some(RESPONSIVE_COMPUTE_MS),
    )
    .await;
    assert!(
        native.contains(&pidroid_core::codemode::wire::compute_timeout_message(
            RESPONSIVE_COMPUTE_MS
        )),
        "{native}"
    );
}

/// A script that counts once, then computes natively for a few seconds (well under
/// `CODEMODE_COMPUTE_MS` in a desktop debug build) and returns the count. The needle has two
/// characters that match at every position but the second: quickjs-ng finds a single character
/// with `memchr`, far too fast to be killed in the middle.
const COUNT_THEN_COMPUTE: &str = r#"const n = await tools.debug_count({});
const s = "a".repeat(4 << 20);
let k = 0;
for (let i = 0; i < 80; i++) k += s.indexOf("ax");
return [n, k];"#;

/// Runs [`COUNT_THEN_COMPUTE`] on `cfg` and kills the agent while the child computes; returns
/// the child's pid.
async fn kill_while_computing(cfg: &AgentConfig, dir: &Path) -> u32 {
    let agent = boot(cfg).await;
    let before = codemode_children();
    let pid = tokio::select! {
        out = within("submit", agent.submit("run it", "r1", None)) => {
            panic!("the turn ended before the kill: {out:?}")
        }
        p = async {
            let p = new_child(&before).await;
            until("the count", || count_lines(dir) == 1).await;
            // Well into the native loop.
            tokio::time::sleep(Duration::from_millis(300)).await;
            p
        } => p,
    };
    assert!(alive(pid), "the child computes");
    drop(agent);
    pid
}

/// Killed (main side) while the child computes: the child exits too, and after the restart the
/// script replays from the journal in a fresh child and completes, with `debug_count` run once.
#[tokio::test(flavor = "multi_thread")]
async fn app_killed_while_child_runs_replays() {
    let _serial = SERIAL.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let server = server(&[&codemode_sse(COUNT_THEN_COMPUTE)]).await;
    let cfg = kill_config(dir.path(), &server, None, None);
    let old = kill_while_computing(&cfg, dir.path()).await;
    until("the old child's exit", || !alive(old)).await;

    let agent = boot(&cfg).await;
    let before = codemode_children();
    let resume = agent.resume();
    let (wake, fresh) = tokio::join!(within("resume", resume), new_child(&before));
    wake.unwrap();
    assert_ne!(fresh, old);
    let results = tool_results(&agent).await;
    assert_eq!(results.len(), 1, "{results:?}");
    let text = &results[0];
    assert!(
        text.starts_with(&framed("codemode", "Script completed")),
        "{text}"
    );
    assert!(text.contains("-80"), "{text}");
    assert_eq!(count_lines(dir.path()), 1, "debug_count ran again");
    assert!(codemode_children().is_empty());
    within("close", agent.close()).await.unwrap();
}

/// A script killed under one sandbox cannot resume under another: restarted with another
/// interrupt budget (part of the VM's fingerprint), the call ends with upstream's text
/// (pi-durable 1.8.0 `dist/codemode/codemode.js` L431; `codemode.test.ts` L822).
#[tokio::test(flavor = "multi_thread")]
async fn fingerprint_change_refuses_resume() {
    let _serial = SERIAL.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let server = server(&[&codemode_sse(COUNT_THEN_COMPUTE)]).await;
    let cfg = kill_config(dir.path(), &server, None, None);
    kill_while_computing(&cfg, dir.path()).await;

    let cfg = kill_config(dir.path(), &server, None, Some(50_000));
    let agent = boot(&cfg).await;
    let text = resumed_result(&agent).await;
    assert!(
        text.contains("The script cannot resume: the sandbox changed since it started"),
        "{text}"
    );
    assert!(text.contains("budget 100000 -> "), "{text}");
    assert!(text.contains("budget 50000)"), "{text}");
    assert_eq!(count_lines(dir.path()), 1);
    within("close", agent.close()).await.unwrap();
}

// ---- Plan 2c Task 11: the measurements (`codemodeProbe` on the emulator) ----

/// `codemodeProbe`'s arguments: every one has the plan's value by default, and an unknown key
/// is refused.
#[test]
fn codemode_ops_parse() {
    use pidroid_core::codemode::probe::ProbeArgs;
    let defaults: ProbeArgs = serde_json::from_value(json!({})).unwrap();
    assert_eq!(defaults, ProbeArgs::default());
    assert_eq!(defaults.spawns, 10);
    assert_eq!(defaults.roundtrips, 50);
    assert_eq!(defaults.reference_bytes, 16 << 20);
    let some: ProbeArgs =
        serde_json::from_value(json!({"spawns": 3, "referenceBytes": 1024})).unwrap();
    assert_eq!((some.spawns, some.reference_bytes), (3, 1024));
    assert_eq!(some.roundtrips, 50);
    let bad = serde_json::from_value::<ProbeArgs>(json!({"spawn": 3})).unwrap_err();
    assert!(bad.to_string().contains("unknown field"), "{bad}");
}
