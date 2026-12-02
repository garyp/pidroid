//! The codemode built-in (plan 2c Task 3): pi-durable's `createCodemodeExtension` over the
//! native remote (`runtime-js/src/codemode-remote.ts`), installed by default with upstream's
//! chaining guideline (pi-coding-agent 1.7.0 `dist/extensions/codemode/tool.js` L44) as its own
//! prompt section, and Stop killing a script's child at once, also mid-native-call.
//!
//! Each fixture `fixtures/codemode_<name>.sse` is one model answer calling `codemode` with a
//! script; every later request gets the hello fixture. The scripts call the test-only
//! `debug_count` tool, which appends a line to `/workspace/debug-count.txt` and returns the
//! file's line count.

mod common;

use std::collections::BTreeSet;
use std::path::Path;
use std::time::{Duration, Instant};

use common::{test_config, tool_details};
use pidroid_core::agent::{Agent, AgentError};
use serde_json::Value;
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

/// Upstream's guideline, verbatim (pi-coding-agent 1.7.0 `tool.js` L44; plan 2c "Copy").
const GUIDELINE: &str = "Use codemode to batch independent tool calls (Promise.allSettled), chain them, or filter large output, instead of many separate calls.";

/// One test at a time: the Stop test tells its script's child from the others by being the only
/// test running scripts.
static SERIAL: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// A fixture as one `Chunk` per SSE event, then `End`.
fn script(fixture: &str) -> Vec<Step> {
    let mut steps: Vec<Step> = fixture
        .split_inclusive("\n\n")
        .map(|ev| Step::Chunk(ev.as_bytes().to_vec()))
        .collect();
    steps.push(Step::End);
    steps
}

/// Requests get `answers` in order, then the hello fixture.
async fn server(answers: &[&str]) -> ScriptedServer {
    let mut scripts: Vec<_> = answers.iter().map(|a| script(a)).collect();
    scripts.extend((0..4).map(|_| script(HELLO)));
    ScriptedServer::start(vec![("/v1/messages", scripts)]).await
}

async fn within<T>(what: &str, f: impl std::future::Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(60), f)
        .await
        .unwrap_or_else(|_| panic!("{what} did not finish within 60 s"))
}

/// An agent on `dir` with the debug tools.
async fn start(dir: &Path, server: &ScriptedServer) -> Agent {
    let mut cfg = test_config(dir, &server.origin());
    cfg.debug_tools = true;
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
    let guideline = format!("<codemode_guideline>\n{GUIDELINE}\n</codemode_guideline>");
    assert_eq!(system.matches(&guideline).count(), 1, "{system}");
    let section = system
        .split("<codemode>")
        .nth(1)
        .and_then(|s| s.split("</codemode>").next())
        .unwrap_or_else(|| panic!("no codemode section in {system}"));
    assert!(section.contains("debug_count"), "{section}");
    // `models: false`: no `models.*` tools.
    assert!(
        !tools.iter().any(|t| t.starts_with("pi.codemode.")),
        "{tools:?}"
    );
    within("close", agent.close()).await.unwrap();
}

/// `codemode` is a model-only tool (`callers: ["model"]`, pi-durable `codemode.js` L70): a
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
/// row would hold both slots (`MAX_CODEMODE_VMS`) for up to the 30 s compute limit if they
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
