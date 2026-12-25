//! Plan 2a Task 8: the agent proposes an extension from its draft (`propose_extension`), Rust
//! stages a snapshot of the draft with a card the user reviews in the Inbox, and only the
//! user's answer installs it, hot, keeping the previous version when the new one fails.
//!
//! Plan 2b Task 6: the draft's tests run in the sandbox first; a failing suite makes no card,
//! and the card shows the passed run.

use crate::common;

use common::{script, within};

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use common::{gate, test_config};
use pidroid_core::app::{App, AppConfig, AppStatus};
use pidroid_core::broker::capability::Mode;
use pidroid_core::broker::card::card_details;
use pidroid_core::broker::GrantKind;
use pidroid_core::broker::{ApprovalAnswer, GrantScope, GrantSpec};
use pidroid_core::device::RecordingDevice;
use pidroid_core::ext::proposal::{MAX_DIFF_BYTES, PREVIOUS_CHANGED};
use pidroid_core::ext::{api_stamp, read_draft};
use pidroid_core::policy::NoticeKind;
use pidroid_core::runtime::Message;
use pidroid_core::ui::api::types::{UiExtensionProposal, UiInbox};
use pidroid_core::waker::RecordingPlatform;
use serde_json::{json, Value};
use test_support::ScriptedServer;

const HELLO: &str = include_str!("fixtures/anthropic_hello.sse");
const PROPOSE: &str = include_str!("fixtures/anthropic_tool_propose.sse");
const GREETER_TS: &str = include_str!("fixtures/ext/greeter/index.ts");
const GREETER_TEST: &str = include_str!("fixtures/ext/greeter/test.ts");
const GREETER_PKG: &str = include_str!("fixtures/ext/greeter/package.json");
const NOTIFIER: [(&str, &str); 4] = [
    (
        "package.json",
        include_str!("fixtures/ext/notifier/package.json"),
    ),
    ("index.ts", include_str!("fixtures/ext/notifier/index.ts")),
    (
        "lib/text.ts",
        include_str!("fixtures/ext/notifier/lib/text.ts"),
    ),
    ("test.ts", include_str!("fixtures/ext/notifier/test.ts")),
];
const PROPOSED: &str =
    "Proposed greeter 1.0.0. The user reviews it in the Inbox; it is not installed until they approve.";
const NET: &str = r#"{"verb":"read","url":"https://api.example.com/"}"#;

/// One Anthropic SSE answer that calls each of `calls` (a tool name and its input).
fn tool_calls_sse(calls: &[(&str, Value)]) -> String {
    let ev = |t: &str, d: Value| format!("event: {t}\ndata: {d}\n\n");
    let mut out = vec![ev(
        "message_start",
        json!({"type":"message_start","message":{"id":"msg_0","type":"message","role":"assistant","model":"claude-haiku-5-5","content":[],"stop_reason":null,"stop_sequence":null,"usage":{"input_tokens":10,"output_tokens":0}}}),
    )];
    for (i, (tool, input)) in calls.iter().enumerate() {
        out.push(ev(
            "content_block_start",
            json!({"type":"content_block_start","index":i,"content_block":{"type":"tool_use","id":format!("toolu_{i}"),"name":tool,"input":{}}}),
        ));
        out.push(ev(
            "content_block_delta",
            json!({"type":"content_block_delta","index":i,"delta":{"type":"input_json_delta","partial_json":input.to_string()}}),
        ));
        out.push(ev(
            "content_block_stop",
            json!({"type":"content_block_stop","index":i}),
        ));
    }
    out.push(ev(
        "message_delta",
        json!({"type":"message_delta","delta":{"stop_reason":"tool_use","stop_sequence":null},"usage":{"output_tokens":12}}),
    ));
    out.push(ev("message_stop", json!({"type":"message_stop"})));
    out.concat()
}

/// A scripted model turn: the model's tool calls, then the hello answer.
enum Turn {
    Propose,
    Greet,
    Calls(Vec<(&'static str, Value)>),
}

async fn model(turns: &[Turn]) -> ScriptedServer {
    let greet = || {
        tool_calls_sse(&[(
            "greet",
            json!({"name": "Ada", "path": "/workspace/hello.txt"}),
        )])
    };
    let scripts = turns
        .iter()
        .flat_map(|t| {
            let call = match t {
                Turn::Propose => PROPOSE.to_string(),
                Turn::Greet => greet(),
                Turn::Calls(calls) => tool_calls_sse(calls),
            };
            vec![script(&call), script(HELLO)]
        })
        .collect();
    ScriptedServer::start(vec![("/v1/messages", scripts)]).await
}

async fn running(dir: &Path, server: &ScriptedServer) -> Arc<App> {
    let app = App::new(AppConfig::new(
        test_config(dir, &server.origin()),
        RecordingPlatform::new(),
    ));
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    app
}

/// The greeter's `package.json` at `version`, with `extra` capability requests for `greet`.
fn package_json(version: &str, extra: &[&str]) -> String {
    let mut caps = vec![json!({"verb": "write", "file": "{args.path}"})];
    caps.extend(
        extra
            .iter()
            .map(|e| serde_json::from_str::<Value>(e).unwrap()),
    );
    serde_json::to_string_pretty(&json!({
        "name": "greeter",
        "version": version,
        "description": "Greets someone by name and saves the greeting to a file.",
        "type": "module",
        "pidroid": {
            "extensions": ["./index.ts"],
            "test": "./test.ts",
            "capabilities": {"greet": caps},
            "toolViews": {"greet": {"displayName": "Greet", "icon": "tool", "summary": "{args.name}"}},
        },
    }))
    .unwrap()
        + "\n"
}

fn draft_dir(dir: &Path) -> PathBuf {
    dir.join("vfs/workspace/ext-drafts/greeter")
}

/// Writes the greeter draft at `version`: its greeting `greeting`, `prelude` at the top of
/// `index.ts`, and `extra` capability requests.
fn write_draft(dir: &Path, version: &str, greeting: &str, prelude: &str, extra: &[&str]) {
    let d = draft_dir(dir);
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join("package.json"), package_json(version, extra)).unwrap();
    std::fs::write(
        d.join("index.ts"),
        format!("{prelude}{}", GREETER_TS.replace("Hello", greeting)),
    )
    .unwrap();
    std::fs::write(d.join("test.ts"), GREETER_TEST.replace("Hello", greeting)).unwrap();
}

/// The greeter draft's `test.ts` replaced by `test`.
fn write_test(dir: &Path, test: &str) {
    std::fs::write(draft_dir(dir).join("test.ts"), test).unwrap();
}

/// Asserts `tests` is a card's passed line for `n` tests: `passed: 1 test in 0.4 s`.
fn assert_passed(tests: &str, n: usize) {
    let unit = if n == 1 { "test" } else { "tests" };
    let re = regex::Regex::new(&format!(r"^passed: {n} {unit} in \d+\.\d s$")).unwrap();
    assert!(re.is_match(tests), "{tests}");
}

/// What only the agent runtime throws at load: in the sandbox, `pidroid:device` is a mock
/// (`vi.fn` has `.mock`), so the draft's tests still pass (preflight Q10).
fn agent_only(statement: &str) -> String {
    format!("import {{ share }} from \"pidroid:device\";\nif (!(\"mock\" in share)) {statement}\n")
}

async fn tool_results(app: &App) -> Vec<String> {
    app.with_agent(async |a| {
        let out = a
            .debug_call("agent", "debugToolResults", "[]")
            .await
            .unwrap();
        serde_json::from_str::<Vec<String>>(&out).unwrap()
    })
    .await
    .unwrap()
}

async fn last_result(app: &App) -> String {
    tool_results(app).await.pop().unwrap()
}

/// Waits (at most 10 s) until the Inbox satisfies `ok`, and returns it.
async fn inbox_until(app: &App, what: &str, ok: impl Fn(&UiInbox) -> bool) -> Arc<UiInbox> {
    let mut rx = app.watch_inbox();
    let res = tokio::time::timeout(Duration::from_secs(10), rx.wait_for(|i| ok(i)))
        .await
        .map(|r| r.map(|v| v.clone()));
    match res {
        Ok(Ok(v)) => v,
        _ => panic!("{what}: not seen within 10 s; last {:?}", *rx.borrow()),
    }
}

/// Submits a turn (the model proposes) and returns the one card.
async fn propose(app: &App) -> UiExtensionProposal {
    within("submit", app.submit_text("propose it", vec![]))
        .await
        .unwrap();
    let inbox = inbox_until(app, "a card", |i| i.extensions.len() == 1).await;
    let card = inbox.extensions[0].clone();
    assert!(
        card.created_ms.is_some_and(|t| t > 0),
        "the card says when it arrived"
    );
    card
}

async fn greet(app: &App) -> String {
    within("submit", app.submit_text("greet Ada", vec![]))
        .await
        .unwrap();
    last_result(app).await
}

fn digest12(dir: &Path) -> String {
    let digest = read_draft(dir).unwrap().digest();
    digest.iter().take(6).map(|b| format!("{b:02x}")).collect()
}

/// The lines of `diff` that start with `-` or `+`, file headers left out.
fn changed_lines(diff: &str) -> Vec<&str> {
    diff.lines()
        .filter(|l| {
            (l.starts_with('-') || l.starts_with('+'))
                && !l.starts_with("---")
                && !l.starts_with("+++")
        })
        .collect()
}

/// The part of `diff` about `file`.
fn diff_of<'a>(diff: &'a str, file: &str) -> &'a str {
    let start = diff
        .find(&format!("+++ b/{file}"))
        .unwrap_or_else(|| panic!("no diff of {file}: {diff}"));
    let rest = &diff[start..];
    match rest[1..].find("\n--- ") {
        Some(end) => &rest[..end + 1],
        None => rest,
    }
}

fn changes(card: &UiExtensionProposal) -> Vec<(String, String, String)> {
    card.capabilities
        .iter()
        .map(|c| (c.tool.clone(), c.request.clone(), c.change.clone()))
        .collect()
}

#[tokio::test]
async fn proposal_card_shows_the_snapshot() {
    let dir = tempfile::tempdir().unwrap();
    let pkg = package_json("1.0.0", &[]);
    let base = "/workspace/ext-drafts/greeter";
    // The three files are written by parallel tool calls in one answer.
    let server = model(&[
        Turn::Calls(vec![
            (
                "write",
                json!({"path": format!("{base}/package.json"), "content": pkg}),
            ),
            (
                "write",
                json!({"path": format!("{base}/index.ts"), "content": GREETER_TS}),
            ),
            (
                "write",
                json!({"path": format!("{base}/test.ts"), "content": GREETER_TEST}),
            ),
        ]),
        Turn::Propose,
    ])
    .await;
    let app = running(dir.path(), &server).await;
    within("submit", app.submit_text("write the draft", vec![]))
        .await
        .unwrap();
    let card = propose(&app).await;
    assert_eq!(last_result(&app).await, PROPOSED);
    // The card names the conversation and tool call it was proposed in, to show there too.
    let shown = app.watch_conversation().borrow().conversation_id.clone();
    assert!(!shown.is_empty());
    assert_eq!(card.conversation_id.as_deref(), Some(shown.as_str()));
    assert_eq!(card.call_id.as_deref(), Some("toolu_1"));
    assert_eq!(card.name, "greeter");
    assert_eq!(card.version, "1.0.0");
    assert_eq!(card.previous, None);
    assert_eq!(
        card.description.as_deref(),
        Some("Greets someone by name and saves the greeting to a file.")
    );
    assert_eq!(
        changes(&card),
        vec![(
            "greet".to_string(),
            "Change or delete files at {args.path}".to_string(),
            "added".to_string()
        )]
    );
    let files: Vec<(String, i64)> = card
        .files
        .iter()
        .map(|f| (f.path.clone(), f.bytes))
        .collect();
    assert_eq!(
        files,
        vec![
            ("index.ts".to_string(), GREETER_TS.len() as i64),
            ("package.json".to_string(), pkg.len() as i64),
            ("test.ts".to_string(), GREETER_TEST.len() as i64),
        ]
    );
    // The new files, whole.
    let index = diff_of(&card.diff, "index.ts");
    assert!(index.contains("+  name: \"greet\","), "{index}");
    assert!(
        changed_lines(index).iter().all(|l| l.starts_with('+')),
        "{index}"
    );
    assert_eq!(card.diff_truncated, 0);
    assert_passed(&card.tests, 1);
    assert_eq!(card.digest12, digest12(&draft_dir(dir.path())));
    // Nothing is installed by a proposal.
    assert!(app.extensions().await.unwrap().is_empty());
    assert!(!dir.path().join("vfs/extensions/greeter").exists());
}

/// Spec §10 target "extension without rebuild" (the Phase 2 authoring-loop test): the model
/// writes a draft with its tests and proposes it; the card shows the passed tests; the user
/// approves; the next turn calls the new tool. All in one running `App`, with no restart.
#[tokio::test]
async fn authoring_loop_draft_to_enabled() {
    let dir = tempfile::tempdir().unwrap();
    let base = "/workspace/ext-drafts/greeter";
    let server = model(&[
        Turn::Calls(vec![
            (
                "write",
                json!({"path": format!("{base}/package.json"), "content": GREETER_PKG}),
            ),
            (
                "write",
                json!({"path": format!("{base}/index.ts"), "content": GREETER_TS}),
            ),
            (
                "write",
                json!({"path": format!("{base}/test.ts"), "content": GREETER_TEST}),
            ),
        ]),
        Turn::Propose,
        Turn::Greet,
    ])
    .await;
    let app = running(dir.path(), &server).await;
    let boots = app.with_agent(async |a| a.debug_boots()).await.unwrap();
    within("submit", app.submit_text("write the draft", vec![]))
        .await
        .unwrap();
    let card = propose(&app).await;
    assert_eq!(last_result(&app).await, PROPOSED);
    assert_passed(&card.tests, 1);
    within("answer", app.answer_extension_proposal(card.id, true))
        .await
        .unwrap();
    inbox_until(&app, "the card gone", |i| i.extensions.is_empty()).await;
    assert_eq!(greet(&app).await, "Hello, Ada!");
    assert_eq!(
        std::fs::read_to_string(dir.path().join("vfs/workspace/hello.txt")).unwrap(),
        "Hello, Ada!"
    );
    let after = app.with_agent(async |a| a.debug_boots()).await.unwrap();
    assert_eq!(after, boots, "no runtime restart");
}

/// Asserts that no card and no staging directory exist.
fn assert_nothing_staged(app: &App, dir: &Path) {
    let inbox = app.watch_inbox().borrow().clone();
    assert!(inbox.extensions.is_empty(), "{inbox:?}");
    assert_eq!(
        std::fs::read_dir(dir.join("ext-staging"))
            .map(|d| d.count())
            .unwrap_or(0),
        0
    );
}

/// Owner decision: a failing suite refuses the proposal; the agent gets the failures.
#[tokio::test]
async fn failing_tests_make_no_card() {
    let dir = tempfile::tempdir().unwrap();
    write_draft(dir.path(), "1.0.0", "Hello", "", &[]);
    write_test(dir.path(), &GREETER_TEST.replace("Hello", "Bye"));
    let server = model(&[Turn::Propose]).await;
    let app = running(dir.path(), &server).await;
    within("submit", app.submit_text("propose it", vec![]))
        .await
        .unwrap();
    let result = last_result(&app).await;
    assert!(
        result.starts_with("The tests failed (1 of 1), so nothing was proposed:\n"),
        "{result}"
    );
    assert!(
        result.contains("\n- greet > greets by name and saves the greeting: "),
        "{result}"
    );
    assert_nothing_staged(&app, dir.path());
}

#[tokio::test]
async fn tests_that_cannot_load_make_no_card() {
    let dir = tempfile::tempdir().unwrap();
    write_draft(dir.path(), "1.0.0", "Hello", "", &[]);
    write_test(dir.path(), "import { nope } from \"nowhere\";\nnope();\n");
    let server = model(&[Turn::Propose]).await;
    let app = running(dir.path(), &server).await;
    within("submit", app.submit_text("propose it", vec![]))
        .await
        .unwrap();
    let result = last_result(&app).await;
    assert!(
        result.starts_with(
            "The tests could not run, so nothing was proposed: its tests failed to load:"
        ),
        "{result}"
    );
    assert_nothing_staged(&app, dir.path());
}

/// Review Focus 4: two proposals in one answer (parallel tool calls) both run their tests, one
/// after the other, and both get cards.
#[tokio::test]
async fn parallel_proposals_both_get_cards() {
    let dir = tempfile::tempdir().unwrap();
    write_draft(dir.path(), "1.0.0", "Hello", "", &[]);
    let notifier = dir.path().join("vfs/workspace/ext-drafts/notifier");
    for (path, text) in NOTIFIER {
        let file = notifier.join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }
    let server = model(&[Turn::Calls(vec![
        ("propose_extension", json!({"name": "greeter"})),
        ("propose_extension", json!({"name": "notifier"})),
    ])])
    .await;
    let app = running(dir.path(), &server).await;
    within("submit", app.submit_text("propose both", vec![]))
        .await
        .unwrap();
    let inbox = inbox_until(&app, "two cards", |i| i.extensions.len() == 2).await;
    let mut names: Vec<&str> = inbox.extensions.iter().map(|c| c.name.as_str()).collect();
    names.sort();
    assert_eq!(names, ["greeter", "notifier"]);
    for card in &inbox.extensions {
        assert_passed(&card.tests, 1);
    }
    let runs = app
        .with_agent(async |a| a.extension_tests().debug_runs())
        .await
        .unwrap();
    assert_eq!(runs, 2);
}

/// Preflight Q12 (review): a proposal the store would refuse (here an installed version) is
/// refused before its tests run.
#[tokio::test]
async fn installed_version_is_refused_before_the_tests() {
    let dir = tempfile::tempdir().unwrap();
    write_draft(dir.path(), "1.0.0", "Hello", "", &[]);
    let server = model(&[Turn::Propose, Turn::Propose]).await;
    let app = running(dir.path(), &server).await;
    let card = propose(&app).await;
    within("answer", app.answer_extension_proposal(card.id, true))
        .await
        .unwrap();
    let runs = async || {
        app.with_agent(async |a| a.extension_tests().debug_runs())
            .await
            .unwrap()
    };
    assert_eq!(runs().await, 1);
    within("submit", app.submit_text("propose again", vec![]))
        .await
        .unwrap();
    let result = last_result(&app).await;
    assert!(
        result.contains("version 1.0.0 of greeter is already installed"),
        "{result}"
    );
    assert_eq!(runs().await, 1, "no sandbox run for a refusal");
    assert_nothing_staged(&app, dir.path());
}

/// The installed version keeps the API stamp its tests passed under.
#[tokio::test]
async fn install_records_the_stamp() {
    let dir = tempfile::tempdir().unwrap();
    write_draft(dir.path(), "1.0.0", "Hello", "", &[]);
    let server = model(&[Turn::Propose]).await;
    let app = running(dir.path(), &server).await;
    let card = propose(&app).await;
    within("answer", app.answer_extension_proposal(card.id, true))
        .await
        .unwrap();
    let versions = app
        .with_agent(async |a| a.extensions().versions().unwrap())
        .await
        .unwrap();
    assert_eq!(versions.len(), 1);
    assert_eq!(
        versions[0].tests_stamp.as_deref(),
        Some(api_stamp().as_str())
    );
}

/// Review Focus 1.
#[tokio::test]
async fn install_uses_the_snapshot_not_the_draft() {
    let dir = tempfile::tempdir().unwrap();
    write_draft(dir.path(), "1.0.0", "Hello", "", &[]);
    let staged = std::fs::read_to_string(draft_dir(dir.path()).join("index.ts")).unwrap();
    let server = model(&[Turn::Propose, Turn::Greet]).await;
    let app = running(dir.path(), &server).await;
    let card = propose(&app).await;
    write_draft(dir.path(), "1.0.0", "Bye", "", &[]);
    within(
        "answer",
        app.answer_extension_proposal(card.id.clone(), true),
    )
    .await
    .unwrap();
    inbox_until(&app, "the card gone", |i| i.extensions.is_empty()).await;
    assert_eq!(greet(&app).await, "Hello, Ada!");
    assert_eq!(
        std::fs::read_to_string(dir.path().join("vfs/extensions/greeter/1.0.0/index.ts")).unwrap(),
        staged
    );
    let exts = app.extensions().await.unwrap();
    assert_eq!(exts.len(), 1);
    assert_eq!(exts[0].name, "greeter");
    assert_eq!(exts[0].active.as_deref(), Some("1.0.0"));
    assert_eq!(exts[0].versions[0].digest12, card.digest12);
    assert_eq!(exts[0].versions[0].load_error, None);
}

#[tokio::test]
async fn update_shows_capability_and_source_diff() {
    let dir = tempfile::tempdir().unwrap();
    write_draft(dir.path(), "1.0.0", "Hello", "", &[]);
    let server = model(&[Turn::Propose, Turn::Propose]).await;
    let app = running(dir.path(), &server).await;
    let card = propose(&app).await;
    within("answer", app.answer_extension_proposal(card.id, true))
        .await
        .unwrap();
    inbox_until(&app, "the card gone", |i| i.extensions.is_empty()).await;
    write_draft(dir.path(), "1.0.1", "Hi", "", &[NET]);
    let card = propose(&app).await;
    assert_eq!(card.version, "1.0.1");
    assert_eq!(card.previous.as_deref(), Some("1.0.0"));
    assert_eq!(
        changes(&card),
        vec![
            (
                "greet".to_string(),
                "Change or delete files at {args.path}".to_string(),
                "same".to_string()
            ),
            (
                "greet".to_string(),
                "Open a page on api.example.com".to_string(),
                "added".to_string()
            ),
        ]
    );
    assert_eq!(
        changed_lines(diff_of(&card.diff, "index.ts")),
        vec![
            "-    const text = `Hello, ${args.name}!`;",
            "+    const text = `Hi, ${args.name}!`;"
        ]
    );
    // The draft's test follows its greeting (preflight Q9).
    assert_eq!(
        changed_lines(diff_of(&card.diff, "test.ts")),
        vec![
            "-      expect(text).toBe(\"Hello, Ada!\");",
            "-      expect(writes).toEqual([[\"/workspace/hello.txt\", \"Hello, Ada!\"]]);",
            "+      expect(text).toBe(\"Hi, Ada!\");",
            "+      expect(writes).toEqual([[\"/workspace/hello.txt\", \"Hi, Ada!\"]]);",
        ]
    );
}

/// Review Focus 5.
#[tokio::test]
async fn failed_update_keeps_the_old_version() {
    let dir = tempfile::tempdir().unwrap();
    write_draft(dir.path(), "1.0.0", "Hello", "", &[]);
    let server = model(&[Turn::Propose, Turn::Propose, Turn::Greet]).await;
    let app = running(dir.path(), &server).await;
    let card = propose(&app).await;
    within("answer", app.answer_extension_proposal(card.id, true))
        .await
        .unwrap();
    inbox_until(&app, "the card gone", |i| i.extensions.is_empty()).await;
    write_draft(
        dir.path(),
        "1.0.1",
        "Hi",
        &agent_only("throw new Error(\"boom at load\");"),
        &[],
    );
    let card = propose(&app).await;
    let res = within("answer", app.answer_extension_proposal(card.id, true)).await;
    assert!(res.is_err(), "{res:?}");
    assert_eq!(greet(&app).await, "Hello, Ada!");
    let exts = app.extensions().await.unwrap();
    assert_eq!(exts[0].active.as_deref(), Some("1.0.0"));
    let new = exts[0]
        .versions
        .iter()
        .find(|v| v.version == "1.0.1")
        .unwrap();
    let err = new.load_error.clone().unwrap_or_default();
    assert!(err.contains("it failed to load: boom at load"), "{err}");
    let notices = app
        .with_agent(async |a| a.notices().unwrap())
        .await
        .unwrap();
    assert!(
        notices.iter().any(|n| n.kind == NoticeKind::ExtensionFailed
            && n.detail["version"] == "1.0.1"
            && n.detail["reason"]
                .as_str()
                .unwrap_or_default()
                .contains("boom at load")),
        "{notices:?}"
    );
}

/// Carry-over from Task 7: a hot install whose load trips the CPU limit goes through the
/// attribution path. Only the new version is blamed (`ExtensionFailed`, its load error); the
/// runtime restarts with the previous version active and working.
#[tokio::test]
async fn hot_install_that_trips_keeps_the_old_version() {
    let dir = tempfile::tempdir().unwrap();
    write_draft(dir.path(), "1.0.0", "Hello", "", &[]);
    let server = model(&[Turn::Propose, Turn::Propose, Turn::Greet]).await;
    let app = running(dir.path(), &server).await;
    let card = propose(&app).await;
    within("answer", app.answer_extension_proposal(card.id, true))
        .await
        .unwrap();
    inbox_until(&app, "the card gone", |i| i.extensions.is_empty()).await;
    write_draft(
        dir.path(),
        "1.0.1",
        "Hi",
        &agent_only("while (true) {}"),
        &[],
    );
    let card = propose(&app).await;
    let res = within("answer", app.answer_extension_proposal(card.id, true)).await;
    let err = res.unwrap_err().to_string();
    assert!(
        err.contains("it used too much time or memory while loading"),
        "{err}"
    );
    let exts = app.extensions().await.unwrap();
    assert_eq!(exts[0].active.as_deref(), Some("1.0.0"));
    let new = exts[0]
        .versions
        .iter()
        .find(|v| v.version == "1.0.1")
        .unwrap();
    assert_eq!(
        new.load_error.as_deref(),
        Some("it used too much time or memory while loading")
    );
    assert_eq!(greet(&app).await, "Hello, Ada!");
}

#[tokio::test]
async fn rollback_and_disable() {
    let dir = tempfile::tempdir().unwrap();
    write_draft(dir.path(), "1.0.0", "Hello", "", &[]);
    let server = model(&[
        Turn::Propose,
        Turn::Propose,
        Turn::Greet,
        Turn::Greet,
        Turn::Greet,
    ])
    .await;
    let app = running(dir.path(), &server).await;
    for version in ["1.0.0", "1.0.1"] {
        write_draft(
            dir.path(),
            version,
            if version == "1.0.0" { "Hello" } else { "Hi" },
            "",
            &[],
        );
        let card = propose(&app).await;
        within("answer", app.answer_extension_proposal(card.id, true))
            .await
            .unwrap();
        inbox_until(&app, "the card gone", |i| i.extensions.is_empty()).await;
    }
    assert_eq!(greet(&app).await, "Hi, Ada!");
    within(
        "rollback",
        app.set_extension_active("greeter".into(), Some("1.0.0".into())),
    )
    .await
    .unwrap();
    assert_eq!(greet(&app).await, "Hello, Ada!");
    assert_eq!(
        app.extensions().await.unwrap()[0].active.as_deref(),
        Some("1.0.0")
    );

    within("disable", app.set_extension_active("greeter".into(), None))
        .await
        .unwrap();
    assert_eq!(app.extensions().await.unwrap()[0].active, None);
    // Fix round 1: its `pidroid:*` instances are refused at once (the loaded set dropped it).
    let refused = app
        .with_agent(async |a| {
            let args = json!({"ext": "greeter", "path": "/device/notify",
                              "args": {"op": "post", "title": "t", "text": "x"}});
            a.debug_host_call("device_call", Message::json(args.to_string()))
                .await
                .unwrap_err()
        })
        .await
        .unwrap();
    assert_eq!(
        refused,
        r#"DeviceError {"code":"invalid_args","arg":"ext","rule":"unknown"}"#
    );
    let before = server.requests().len();
    // P21: the Harness writes its `unavailable` error result for the removed tool.
    let unavailable = greet(&app).await;
    assert!(
        unavailable.contains("Tool greet is not available"),
        "{unavailable}"
    );
    // The model sees no `greet`: pi-ai's continued thread removes the tool from what it was
    // offered (a `tool_removal` of `greet`), and no list offers it again.
    let body: Value = serde_json::from_slice(&server.requests()[before].body).unwrap();
    let offered: Vec<&str> = body["tools"]
        .as_array()
        .map(|t| t.iter().filter_map(|t| t["name"].as_str()).collect())
        .unwrap_or_default();
    assert!(!offered.contains(&"greet"), "{offered:?}");
    let removed: Vec<&str> = body["messages"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|m| m["content"].as_array())
        .flatten()
        .filter(|c| c["type"] == "tool_removal")
        .filter_map(|c| c["tool"]["name"].as_str())
        .collect();
    assert_eq!(removed, vec!["greet"], "{body}");
}

/// Fix round 1: a diff past 256 KiB is cut (the rest counted), so the card fits its cap and
/// stages; and the Inbox reuses the cards when only an approval or notice changed.
#[tokio::test]
async fn large_diff_is_cut_and_cards_are_cached() {
    let dir = tempfile::tempdir().unwrap();
    // 1,200 lines of 299 characters (~360 KiB): within the 512 KiB file cap.
    let wide: String = (0..1_200)
        .map(|i| format!("// {i:04} {}\n", "z".repeat(291)))
        .collect();
    write_draft(dir.path(), "1.0.0", "Hello", &wide, &[]);
    let server = model(&[Turn::Propose]).await;
    let app = running(dir.path(), &server).await;
    let card = propose(&app).await;
    assert!(card.diff_truncated > 0, "{}", card.diff_truncated);
    assert!(
        card.diff.len() <= MAX_DIFF_BYTES + 64,
        "{}",
        card.diff.len()
    );
    assert!(
        card.diff
            .ends_with(&format!("… {} more lines\n", card.diff_truncated)),
        "{}",
        &card.diff[card.diff.len() - 60..]
    );

    let reads = app
        .with_agent(async |a| a.extensions().debug_proposal_reads())
        .await
        .unwrap();
    // An approval appears: the Inbox is recomputed, the cards are not read again.
    app.with_agent(async |a| {
        let v = gate(a, "t1", json!([{"verb": "write", "path": "/fs/files/a"}])).await;
        assert_eq!(v["verdict"], "ask", "{v}");
    })
    .await
    .unwrap();
    let inbox = inbox_until(&app, "the approval", |i| i.approvals.len() == 1).await;
    assert_eq!(inbox.extensions.len(), 1);
    let after = app
        .with_agent(async |a| a.extensions().debug_proposal_reads())
        .await
        .unwrap();
    assert_eq!(after, reads, "proposals read again on an approval change");
}

#[tokio::test]
async fn reject_removes_the_card() {
    let dir = tempfile::tempdir().unwrap();
    write_draft(dir.path(), "1.0.0", "Hello", "", &[]);
    let server = model(&[Turn::Propose]).await;
    let app = running(dir.path(), &server).await;
    let card = propose(&app).await;
    let staging = dir.path().join("ext-staging");
    assert_eq!(std::fs::read_dir(&staging).unwrap().count(), 1);
    within(
        "answer",
        app.answer_extension_proposal(card.id.clone(), false),
    )
    .await
    .unwrap();
    inbox_until(&app, "the card gone", |i| i.extensions.is_empty()).await;
    assert_eq!(std::fs::read_dir(&staging).unwrap().count(), 0);
    assert!(app.extensions().await.unwrap().is_empty());
    let rejected: Vec<_> = app
        .activity(100)
        .await
        .unwrap()
        .into_iter()
        .filter(|r| r.kind == "ExtensionRejected")
        .collect();
    assert_eq!(rejected.len(), 1, "{rejected:?}");
    // Answered once: a second answer finds nothing.
    assert!(app.answer_extension_proposal(card.id, true).await.is_err());
}

#[tokio::test]
async fn propose_refuses_bad_drafts() {
    let dir = tempfile::tempdir().unwrap();
    let propose_call = |name: &str| Turn::Calls(vec![("propose_extension", json!({"name": name}))]);
    let server = model(&[
        propose_call("ghost"),
        propose_call("greeter"),
        propose_call("greeter"),
    ])
    .await;
    let app = running(dir.path(), &server).await;
    within("submit", app.submit_text("propose ghost", vec![]))
        .await
        .unwrap();
    let missing = last_result(&app).await;
    assert!(
        missing.contains("/workspace/ext-drafts/ghost: no such directory"),
        "{missing}"
    );

    write_draft(dir.path(), "1.0.0", "Hello", "", &[]);
    let d = draft_dir(dir.path());
    let mut pkg: Value =
        serde_json::from_str(&std::fs::read_to_string(d.join("package.json")).unwrap()).unwrap();
    pkg["pidroid"]["bogus"] = json!(1);
    std::fs::write(d.join("package.json"), pkg.to_string()).unwrap();
    within("submit", app.submit_text("propose bad manifest", vec![]))
        .await
        .unwrap();
    let manifest = last_result(&app).await;
    assert!(
        manifest.contains("pidroid.bogus: unknown key"),
        "{manifest}"
    );

    write_draft(dir.path(), "1.0.0", "Hello", "", &[]);
    std::fs::write(d.join("big.txt"), "x".repeat(513 * 1024)).unwrap();
    within("submit", app.submit_text("propose big", vec![]))
        .await
        .unwrap();
    let big = last_result(&app).await;
    assert!(
        big.contains("big.txt: 525312 bytes; a file may have at most 524288"),
        "{big}"
    );

    let inbox = app.watch_inbox().borrow().clone();
    assert!(inbox.extensions.is_empty(), "{inbox:?}");
    assert_eq!(
        std::fs::read_dir(dir.path().join("ext-staging"))
            .map(|d| d.count())
            .unwrap_or(0),
        0
    );
}

/// Reading the draft is a capability use: with `fs:/workspace:read` denied, a proposal is
/// refused before any card or staging directory exists.
#[tokio::test]
async fn revoked_read_blocks_proposals() {
    let dir = tempfile::tempdir().unwrap();
    write_draft(dir.path(), "1.0.0", "Hello", "", &[]);
    let server = model(&[Turn::Propose]).await;
    let app = running(dir.path(), &server).await;
    app.with_agent(async |a| {
        a.grants()
            .set(GrantSpec {
                verb: pidroid_core::broker::path::Verb::Read,
                path: pidroid_core::broker::path::parse("/fs/workspace").unwrap(),
                matching: pidroid_core::broker::path::Match::Prefix,
                kind: GrantKind::Plain,
                mode: Mode::Deny,
                scope: GrantScope::Always,
                conversation: None,
                label: None,
            })
            .unwrap()
    })
    .await
    .unwrap();
    within("submit", app.submit_text("propose it", vec![]))
        .await
        .unwrap();
    let result = last_result(&app).await;
    assert!(result.contains("CapabilityDenied"), "{result}");
    let inbox = app.watch_inbox().borrow().clone();
    assert!(inbox.extensions.is_empty(), "{inbox:?}");
    assert!(
        !dir.path().join("ext-staging").exists()
            || std::fs::read_dir(dir.path().join("ext-staging"))
                .unwrap()
                .count()
                == 0
    );
}

/// A tool view whose components the catalog does not know is a tool error from the JS
/// built-in, before Rust stages anything.
#[tokio::test]
async fn bad_tool_view_is_a_tool_error() {
    let dir = tempfile::tempdir().unwrap();
    write_draft(dir.path(), "1.0.0", "Hello", "", &[]);
    let d = draft_dir(dir.path());
    let mut pkg: Value =
        serde_json::from_str(&std::fs::read_to_string(d.join("package.json")).unwrap()).unwrap();
    pkg["pidroid"]["toolViews"]["greet"]["components"] =
        json!([{"id": "root", "component": "Rocket"}]);
    std::fs::write(d.join("package.json"), pkg.to_string()).unwrap();
    let server = model(&[Turn::Propose]).await;
    let app = running(dir.path(), &server).await;
    within("submit", app.submit_text("propose it", vec![]))
        .await
        .unwrap();
    let result = last_result(&app).await;
    assert!(
        result.contains("pidroid.toolViews.greet: invalid view components"),
        "{result}"
    );
    let inbox = app.watch_inbox().borrow().clone();
    assert!(inbox.extensions.is_empty(), "{inbox:?}");
}

/// When the active version's files no longer match what was installed there is no diff base:
/// every file shows as new, and the card says so.
#[tokio::test]
async fn previous_unreadable_shows_every_file_as_new() {
    let dir = tempfile::tempdir().unwrap();
    write_draft(dir.path(), "1.0.0", "Hello", "", &[]);
    let server = model(&[Turn::Propose, Turn::Propose]).await;
    let app = running(dir.path(), &server).await;
    let card = propose(&app).await;
    within("answer", app.answer_extension_proposal(card.id, true))
        .await
        .unwrap();
    inbox_until(&app, "the card gone", |i| i.extensions.is_empty()).await;
    let installed = dir.path().join("vfs/extensions/greeter/1.0.0/index.ts");
    let mut src = std::fs::read_to_string(&installed).unwrap();
    src.push_str("\n// changed after install\n");
    std::fs::write(&installed, src).unwrap();
    write_draft(dir.path(), "1.0.1", "Hi", "", &[]);
    let card = propose(&app).await;
    assert_eq!(card.previous.as_deref(), Some("1.0.0"));
    let note = PREVIOUS_CHANGED.replace("<previous>", "1.0.0");
    assert!(note.contains("no longer match what was installed"));
    assert!(card.diff.starts_with(&format!("{note}\n")), "{}", card.diff);
    assert!(card.diff.contains("+++ b/index.ts"), "{}", card.diff);
    assert!(
        changed_lines(diff_of(&card.diff, "index.ts"))
            .iter()
            .any(|l| l.starts_with("+    const text = `Hi")),
        "every line of index.ts is added"
    );
}

/// No host function answers a proposal or installs: `ext_propose` is the only new one (the
/// table is pinned in `fixtures/host_table.txt`, checked by `no_host_fn_answers_approvals`),
/// and only the trusted `App` calls `ExtensionStore::install` and `reject`.
#[tokio::test]
async fn no_runtime_path_installs() {
    let dir = tempfile::tempdir().unwrap();
    let server = model(&[]).await;
    let app = running(dir.path(), &server).await;
    let names = app
        .with_agent(async |a| a.debug_host_names().await)
        .await
        .unwrap();
    let pinned: Vec<String> = include_str!("fixtures/host_table.txt")
        .lines()
        .map(str::to_string)
        .collect();
    assert_eq!(names, pinned);
    assert!(names.contains(&"ext_propose".to_string()));
    for n in &names {
        for bad in ["install", "activate", "answer", "reject", "set_active"] {
            assert!(!n.contains(bad), "host fn {n} matches {bad}");
        }
    }
    // Two stores have an `install`: `ExtensionStore` (the agent's extensions) and `GenerationStore` (PiDroid's own JS
    // overlay generations). A plain `.install(` text match cannot tell them apart, so the scan sorts each production
    // file by whether it names `GenerationStore` (its callers must import that type; a file naming both stores may not
    // call `.install(` at all, asserted below) and pins each store's callers separately.
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let (mut ext_callers, mut gen_callers) = (vec![], vec![]);
    for entry in walk(&src) {
        if entry.extension().is_none_or(|e| e != "rs") || entry.ends_with("frb_generated.rs") {
            continue;
        }
        let text = std::fs::read_to_string(&entry).unwrap();
        // Production code only: a unit-test module sits at the end of its file (and drives the stores directly).
        let text = text.split("#[cfg(test)]").next().unwrap();
        let rel = entry
            .strip_prefix(&src)
            .unwrap()
            .to_string_lossy()
            .into_owned();
        if text.contains("GenerationStore") {
            assert!(
                !text.contains("ExtensionStore") || !text.contains(".install("),
                "{rel} names both stores and installs: the scan cannot tell which"
            );
            if text.contains(".install(") || text.contains(".activate(") {
                gen_callers.push(rel);
            }
        } else if text.contains(".install(") || text.contains(".reject(") {
            ext_callers.push(rel);
        }
    }
    // Every call of the extension store's `install` and `reject` is in the trusted UI's code.
    assert_eq!(ext_callers, vec!["ui/app.rs".to_string()]);
    // `GenerationStore::install` / `activate`, none reachable from the JS runtime (no host fn names jsbuild):
    // `install.rs` (the user's approval of the source card, via `answer_source_proposal`, and Settings'
    // `set_js_generation`) and `reconcile.rs` (the core's own boot-time reconciliation after an update).
    // `jni/debug.rs` also installs (`sourceLoopInstall`) but only exists in a test-hooks build, so it is pinned out here
    // by asserting its module is compiled under that feature alone.
    let debug_only = gen_callers.iter().any(|f| f == "jni/debug.rs");
    assert!(
        debug_only,
        "jni/debug.rs no longer installs: update this test"
    );
    gen_callers.retain(|f| f != "jni/debug.rs");
    let jni_mod = std::fs::read_to_string(src.join("jni/mod.rs")).unwrap();
    assert!(
        jni_mod.contains("#[cfg(feature = \"test-hooks\")]\nmod debug;"),
        "jni/debug.rs must stay compiled only with test-hooks"
    );
    assert_eq!(
        gen_callers,
        vec![
            "jsbuild/install.rs".to_string(),
            "jsbuild/reconcile.rs".to_string()
        ]
    );
}

fn walk(dir: &Path) -> Vec<PathBuf> {
    let mut out = vec![];
    let mut entries: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    entries.sort();
    for p in entries {
        if p.is_dir() {
            out.extend(walk(&p));
        } else {
            out.push(p);
        }
    }
    out
}

/// Five parallel tool calls in one answer (the writer publishes the parts a macrotask apart,
/// which needs `setImmediate`), then another turn.
#[tokio::test]
async fn five_parallel_tool_calls_complete_and_the_next_turn_works() {
    let dir = tempfile::tempdir().unwrap();
    let calls: Vec<(&'static str, Value)> = (0..5)
        .map(|i| {
            (
                "write",
                json!({"path": format!("/workspace/p{i}.txt"), "content": format!("n{i}")}),
            )
        })
        .collect();
    let server = model(&[Turn::Calls(calls), Turn::Greet]).await;
    let app = running(dir.path(), &server).await;
    within("submit", app.submit_text("write five", vec![]))
        .await
        .unwrap();
    assert_eq!(tool_results(&app).await.len(), 5);
    for i in 0..5 {
        assert_eq!(
            std::fs::read_to_string(dir.path().join(format!("vfs/workspace/p{i}.txt"))).unwrap(),
            format!("n{i}")
        );
    }
    within("submit", app.submit_text("again", vec![]))
        .await
        .unwrap();
}

/// Plan 2a P20 (spec §7.10 step 5): a repeated fault (`restart_limit`) of an installed active
/// extension's task gets an Inbox notice that names it (`UiNotice.extension`), so the card can
/// turn it off. A built-in's, an unknown name's or a one-off (`threw`) fault adds none, and
/// Rust refuses a name that is not an installed active extension even from a direct call.
#[tokio::test]
async fn faulted_extension_notice_offers_turn_off() {
    let dir = tempfile::tempdir().unwrap();
    write_draft(dir.path(), "1.0.0", "Hello", "", &[]);
    let server = model(&[Turn::Propose]).await;
    let app = running(dir.path(), &server).await;
    let card = propose(&app).await;
    within("answer", app.answer_extension_proposal(card.id, true))
        .await
        .unwrap();
    let report = |extension: &str, kind: &str, reason: &str| {
        let mut r = json!({
            "kind": kind,
            "task": {"id": 7, "kind": "greeter.job", "conversationId": 2},
            "extension": extension,
            "reason": reason,
        });
        if kind == "task_interrupted" {
            r["restarts"] = json!(10);
        }
        format!(r#"const m = await import("agent"); await m.debugReport({r}); return "ok";"#)
    };
    let eval = async |body: String| {
        let out = app
            .with_agent(async |a| a.debug_eval(&body).await)
            .await
            .unwrap();
        assert_eq!(out.unwrap(), "\"ok\"");
    };
    // Not forwarded: a built-in, an unknown name, a fault that is not repeated.
    eval(report("fs-tools", "task_faulted", "restart_limit")).await;
    eval(report("nope", "task_interrupted", "restart_limit")).await;
    eval(report("greeter", "task_faulted", "threw")).await;
    // Rust refuses names that are not installed active extensions, whoever calls.
    for ext in ["nope", "fs-tools", "../x"] {
        let refused = app
            .with_agent(async |a| {
                let args = json!({"extension": ext, "taskId": "7"});
                a.debug_host_call("ext_faulted", Message::json(args.to_string()))
                    .await
                    .unwrap_err()
            })
            .await
            .unwrap();
        assert!(refused.starts_with("NotFound: "), "{ext}: {refused}");
    }
    let faulted = |i: &UiInbox| {
        i.notices
            .iter()
            .filter(|n| n.extension.is_some())
            .cloned()
            .collect::<Vec<_>>()
    };
    assert!(faulted(&app.watch_inbox().borrow()).is_empty());

    eval(report("greeter", "task_interrupted", "restart_limit")).await;
    let inbox = inbox_until(&app, "the notice", |i| !faulted(i).is_empty()).await;
    let notices = faulted(&inbox);
    assert_eq!(notices.len(), 1, "{notices:?}");
    let n = &notices[0];
    assert_eq!(n.kind, "ExtensionFaulted");
    assert_eq!(n.extension.as_deref(), Some("greeter"));
    assert_eq!(n.title, "An extension keeps failing");
    assert_eq!(
        n.body,
        "greeter 1.0.0: one of its tasks kept failing and was stopped. Turn it off, or dismiss."
    );
    // Again the same day (any task) adds nothing more.
    eval(report("greeter", "task_faulted", "restart_limit")).await;
    assert_eq!(faulted(&app.watch_inbox().borrow()).len(), 1);

    // The card's action: turn the extension off.
    within("turn off", app.set_extension_active("greeter".into(), None))
        .await
        .unwrap();
    assert_eq!(app.extensions().await.unwrap()[0].active, None);
    // Off: a later report names no installed active extension.
    let refused = app
        .with_agent(async |a| {
            let args = json!({"extension": "greeter", "taskId": "8"});
            a.debug_host_call("ext_faulted", Message::json(args.to_string()))
                .await
                .unwrap_err()
        })
        .await
        .unwrap();
    assert!(refused.starts_with("NotFound: "), "{refused}");
    within("shutdown", app.shutdown()).await.unwrap();
}

/// Plan 2a Task 10: the shipped example works as the docs say. The agent copies it from
/// `/resources` into `/workspace/ext-drafts`, proposes it, the user installs it from the card,
/// and its `share_file` then asks for the user's approval before it shares.
#[tokio::test]
async fn shipped_example_installs_and_shares() {
    let dir = tempfile::tempdir().unwrap();
    let server = model(&[
        Turn::Calls(vec![(
            "propose_extension",
            json!({"name": "ask-before-sharing"}),
        )]),
        Turn::Calls(vec![("share_file", json!({"path": "/files/a.txt"}))]),
    ])
    .await;
    let device = Arc::new(RecordingDevice::default());
    let mut cfg = test_config(dir.path(), &server.origin());
    cfg.device = Some(device.clone());
    let app = App::new(AppConfig::new(cfg, RecordingPlatform::new()));
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    // `cp -r /resources/examples/extensions/ask-before-sharing /workspace/ext-drafts/`
    let shipped = dir
        .path()
        .join("vfs/resources/examples/extensions/ask-before-sharing");
    let draft = dir
        .path()
        .join("vfs/workspace/ext-drafts/ask-before-sharing");
    std::fs::create_dir_all(&draft).unwrap();
    for f in ["package.json", "index.ts", "test.ts"] {
        std::fs::copy(shipped.join(f), draft.join(f)).unwrap();
    }
    within("submit", app.submit_text("propose it", vec![]))
        .await
        .unwrap();
    let inbox = inbox_until(&app, "a card", |i| i.extensions.len() == 1).await;
    let card = inbox.extensions[0].clone();
    assert_eq!(card.name, "ask-before-sharing");
    within(
        "answer",
        app.answer_extension_proposal(card.id.clone(), true),
    )
    .await
    .unwrap();
    inbox_until(&app, "the card gone", |i| i.extensions.is_empty()).await;
    assert_eq!(
        app.extensions().await.unwrap()[0].active.as_deref(),
        Some("1.0.0")
    );

    std::fs::write(dir.path().join("vfs/files/a.txt"), "hello").unwrap();
    within("submit", app.submit_text("share it", vec![]))
        .await
        .unwrap();
    assert!(
        device.calls.lock().unwrap().is_empty(),
        "nothing shared before the answer"
    );
    let pending = app.pending_approvals().await.unwrap();
    assert_eq!(pending.len(), 1, "{pending:?}");
    assert_eq!(pending[0].tool, "share_file");
    assert_eq!(
        card_details(&pending[0].request, None),
        vec![("path".to_string(), "/files/a.txt".to_string())]
    );
    let id = pending[0].id.clone();
    within(
        "approve",
        app.with_agent(async |a| {
            a.approvals()
                .answer(&id, ApprovalAnswer::Allow(GrantScope::Once))
                .await
                .unwrap();
            a.resume().await.unwrap();
        }),
    )
    .await
    .unwrap();
    assert_eq!(device.calls.lock().unwrap().len(), 1);
    assert_eq!(last_result(&app).await, r#"{"shown":"activity"}"#);
}
