//! Plan 2a Task 8: the agent proposes an extension from its draft (`propose_extension`), Rust
//! stages a snapshot of the draft with a card the user reviews in the conversation or the Inbox, and only the
//! user's answer installs it, hot, keeping the previous version when the new one fails.
//!
//! Plan 2b Task 6: the draft's tests run in the sandbox first; a failing suite makes no card,
//! and the card shows the passed run.

use crate::common;
use crate::common::review::{answer, proposals, Proposal};
use crate::common::ByKind;

use common::{as_2_5_0, script, within};

use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::sync::Arc;
use std::time::Duration;

use common::{gate, test_config};
use pidroid_core::app::{App, AppConfig, AppStatus};
use pidroid_core::broker::capability::Mode;
use pidroid_core::broker::card::card_details;
use pidroid_core::broker::{ApprovalAnswer, GrantScope, GrantSpec};
use pidroid_core::device::RecordingDevice;
use pidroid_core::ext::proposal::PREVIOUS_CHANGED;
use pidroid_core::ext::{api_stamp, read_draft, Snapshot, TestReport};
use pidroid_core::policy::NoticeKind;
use pidroid_core::runtime::Message;
use pidroid_core::ui::api::types::{UiDiffLine, UiDiffOf, UiInbox, UiItemKind};
use pidroid_core::ui::Answer;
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
const PROPOSED: &str = "Proposed greeter 1.0.0. The user reviews it in this conversation or the Inbox; it is not installed until they approve.";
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
    Say,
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
                Turn::Say => return vec![script(HELLO)],
                Turn::Calls(calls) => tool_calls_sse(calls),
            };
            vec![script(&call), script(HELLO)]
        })
        .collect();
    ScriptedServer::start(vec![("/v1/messages", scripts)]).await
}

async fn running(dir: &Path, server: &ScriptedServer) -> Arc<App> {
    running_on(dir, server, RecordingPlatform::new()).await
}

/// [`running`], telling `platform` what waits.
async fn running_on(
    dir: &Path,
    server: &ScriptedServer,
    platform: Arc<RecordingPlatform>,
) -> Arc<App> {
    let app = App::new(AppConfig::new(test_config(dir, &server.origin()), platform));
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    app
}

/// Waits until the alerts `platform` was given last are `want`: each one's tag and title.
async fn until_told(platform: &RecordingPlatform, want: &[(String, &str)]) {
    until(&format!("told of {want:?}"), || {
        let asks = platform.asks.lock().unwrap();
        asks.last().is_some_and(|last| {
            last.iter()
                .map(|a| (a.tag.clone(), a.title.as_str()))
                .eq(want.iter().cloned())
        })
    })
    .await;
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

/// How often the model request numbered `request` holds `text`.
fn said(server: &ScriptedServer, request: usize, text: &str) -> usize {
    String::from_utf8_lossy(&server.requests()[request].body)
        .matches(text)
        .count()
}

/// The lines of the app's own in the shown conversation.
fn note_lines(app: &App) -> Vec<String> {
    app.watch_conversation()
        .borrow()
        .items
        .iter()
        .filter(|i| i.kind == UiItemKind::Note)
        .map(|i| i.text.clone())
        .collect()
}

async fn until(what: &str, mut ok: impl FnMut() -> bool) {
    within(what, async {
        while !ok() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
}

/// Runs `sql` on the `policy.db` of a stopped app.
fn policy_sql(dir: &Path, sql: &str) {
    let db = rusqlite::Connection::open(dir.join("policy/policy.db")).unwrap();
    db.execute_batch(sql).unwrap();
}

fn count(dir: &Path, sql: &str) -> i64 {
    let db = rusqlite::Connection::open(dir.join("policy/policy.db")).unwrap();
    db.query_row(sql, [], |r| r.get(0)).unwrap()
}

fn staged_dirs(dir: &Path) -> usize {
    std::fs::read_dir(dir.join("ext-staging"))
        .map(|d| d.count())
        .unwrap_or(0)
}

async fn notices_of(app: &App, kind: NoticeKind) -> Vec<Value> {
    app.with_agent(async |a| a.notices().unwrap())
        .await
        .unwrap()
        .into_iter()
        .filter(|n| n.kind == kind)
        .map(|n| n.detail)
        .collect()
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
async fn propose(app: &App) -> Proposal {
    within("submit", app.submit_text("propose it", vec![]))
        .await
        .unwrap();
    let card = proposals(app, 1).await.remove(0);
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

fn changes(card: &Proposal) -> Vec<(String, String, String)> {
    card.capabilities
        .iter()
        .map(|c| (c.tool.clone(), c.request.clone(), c.change.as_str().into()))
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
        .map(|(path, bytes)| (path.clone(), *bytes as i64))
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
    assert_eq!(card.diff_unreadable, 0);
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
    within("answer", answer(&app, card.id, true)).await.unwrap();
    inbox_until(&app, "the card gone", |i| i.reviews().is_empty()).await;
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
    assert!(inbox.reviews().is_empty(), "{inbox:?}");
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

/// Two proposals in one answer (parallel tool calls) both run their tests, one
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
    let cards = proposals(&app, 2).await;
    let mut names: Vec<&str> = cards.iter().map(|c| c.name.as_str()).collect();
    names.sort();
    assert_eq!(names, ["greeter", "notifier"]);
    for card in &cards {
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
    within("answer", answer(&app, card.id, true)).await.unwrap();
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
    within("answer", answer(&app, card.id, true)).await.unwrap();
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

#[tokio::test]
async fn install_uses_the_snapshot_not_the_draft() {
    let dir = tempfile::tempdir().unwrap();
    write_draft(dir.path(), "1.0.0", "Hello", "", &[]);
    let staged = std::fs::read_to_string(draft_dir(dir.path()).join("index.ts")).unwrap();
    let server = model(&[Turn::Propose, Turn::Greet]).await;
    let app = running(dir.path(), &server).await;
    let card = propose(&app).await;
    write_draft(dir.path(), "1.0.0", "Bye", "", &[]);
    within("answer", answer(&app, card.id.clone(), true))
        .await
        .unwrap();
    inbox_until(&app, "the card gone", |i| i.reviews().is_empty()).await;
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
    within("answer", answer(&app, card.id, true)).await.unwrap();
    inbox_until(&app, "the card gone", |i| i.reviews().is_empty()).await;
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

/// Asserts a failed activation: the update's review waits with the reason and Install off, nothing of the new version
/// is installed, the old one stays on, and the card is the only report of it.
async fn assert_failed_activation(app: &App, dir: &Path, reason: &str) {
    let card = proposals(app, 1).await.remove(0);
    let why = card.ui.reason.clone().unwrap_or_default();
    assert!(why.contains(reason), "{why}");
    assert!(why.ends_with("\nVersion 1.0.0 is still on."), "{why}");
    assert!(card.ui.blocked && !card.ui.can_retry, "{:?}", card.ui);
    assert!(!card.ui.applying);
    let exts = app.extensions().await.unwrap();
    assert_eq!(exts[0].active.as_deref(), Some("1.0.0"));
    let versions: Vec<&str> = exts[0]
        .versions
        .iter()
        .map(|v| v.version.as_str())
        .collect();
    assert_eq!(versions, ["1.0.0"]);
    assert!(!dir.join("vfs/extensions/greeter/1.0.1").exists());
    let notices = app
        .with_agent(async |a| a.notices().unwrap())
        .await
        .unwrap();
    assert!(
        notices
            .iter()
            .all(|n| n.kind != NoticeKind::ExtensionFailed),
        "{notices:?}"
    );
    // A blocked review cannot be applied; dismissing it is left.
    assert!(answer(app, card.id.clone(), true).await.is_err());
    answer(app, card.id, false).await.unwrap();
    proposals(app, 0).await;
}

#[tokio::test]
async fn failed_activation_waits_with_the_reason() {
    let dir = tempfile::tempdir().unwrap();
    write_draft(dir.path(), "1.0.0", "Hello", "", &[]);
    let server = model(&[Turn::Propose, Turn::Propose, Turn::Greet]).await;
    let app = running(dir.path(), &server).await;
    let card = propose(&app).await;
    answer(&app, card.id, true).await.unwrap();
    write_draft(
        dir.path(),
        "1.0.1",
        "Hi",
        &agent_only("throw new Error(\"boom at load\");"),
        &[],
    );
    let card = propose(&app).await;
    let err = answer(&app, card.id, true).await.unwrap_err();
    assert!(err.contains("boom at load"), "{err}");
    let before = server.requests().len();
    assert_eq!(greet(&app).await, "Hello, Ada!");
    // The assistant was told why.
    let told = "Updating extension greeter to 1.0.1 failed, and nothing was changed: ";
    assert_eq!(said(&server, before, told), 1);
    assert_eq!(said(&server, before, UPDATED), 0);
    assert_eq!(note_lines(&app), ["You installed greeter 1.0.0."]);
    assert_failed_activation(&app, dir.path(), "boom at load").await;
}

/// Carry-over from Task 7: a hot install whose load trips the CPU limit goes through the
/// attribution path. The runtime restarts with the previous version active and working.
#[tokio::test]
async fn hot_install_that_trips_keeps_the_old_version() {
    let dir = tempfile::tempdir().unwrap();
    write_draft(dir.path(), "1.0.0", "Hello", "", &[]);
    let server = model(&[Turn::Propose, Turn::Propose, Turn::Greet]).await;
    let app = running(dir.path(), &server).await;
    let card = propose(&app).await;
    answer(&app, card.id, true).await.unwrap();
    write_draft(
        dir.path(),
        "1.0.1",
        "Hi",
        &agent_only("while (true) {}"),
        &[],
    );
    let card = propose(&app).await;
    let reason = "it used too much time or memory while loading";
    let err = answer(&app, card.id, true).await.unwrap_err();
    assert!(err.contains(reason), "{err}");
    assert_failed_activation(&app, dir.path(), reason).await;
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
        within("answer", answer(&app, card.id, true)).await.unwrap();
        inbox_until(&app, "the card gone", |i| i.reviews().is_empty()).await;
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

fn diff_of_review(id: &str) -> UiDiffOf {
    UiDiffOf {
        kind: "review".into(),
        id: id.into(),
        commit: None,
        path: None,
    }
}

/// The names of the spools in the data directory `dir`.
fn spools(dir: &Path) -> Vec<String> {
    std::fs::read_dir(dir.join("cache/diffs")).map_or_else(
        |_| Vec::new(),
        |entries| {
            entries
                .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                .collect()
        },
    )
}

/// Every row of the diff of review `id`, chunk by chunk.
async fn all_rows(app: &App, id: &str) -> Vec<UiDiffLine> {
    let of = diff_of_review(id);
    let summary = app.diff_summary(of.clone()).await.unwrap();
    let mut rows = Vec::new();
    for n in 0..summary.chunks {
        rows.extend(
            app.diff_chunk(of.clone(), summary.digest.clone(), n)
                .await
                .unwrap(),
        );
    }
    assert_eq!(rows.len() as i64, summary.rows);
    rows
}

/// A draft of 5,000 added lines, on a card.
async fn long_proposal(dir: &Path, server: &ScriptedServer) -> (Arc<App>, Proposal) {
    let long: String = (0..5_000).map(|i| format!("// line {i}\n")).collect();
    write_draft(dir, "1.0.0", "Hello", &long, &[]);
    let app = running(dir, server).await;
    let card = propose(&app).await;
    (app, card)
}

#[tokio::test]
async fn a_long_diff_is_previewed_on_the_card_and_read_whole_in_chunks() {
    let dir = tempfile::tempdir().unwrap();
    let server = model(&[Turn::Propose]).await;
    let (app, card) = long_proposal(dir.path(), &server).await;
    assert_eq!(card.ui.preview.len(), 40);
    assert!(card.ui.diff_rows >= 5_000, "{}", card.ui.diff_rows);
    assert_eq!(card.ui.diff_unreadable, 0);
    assert!(card.skills.is_empty());

    let rows = all_rows(&app, &card.id).await;
    assert_eq!(rows[..40], card.ui.preview[..]);
    assert!(rows
        .iter()
        .any(|r| r.kind == "added" && r.text == "+// line 4999"));
    let of = diff_of_review(&card.id);
    let digest = card.ui.diff_digest.clone();
    let files = app.diff_files(of.clone(), digest.clone(), 0).await.unwrap();
    let names: Vec<&str> = files.iter().map(|f| f.shown.as_str()).collect();
    assert_eq!(names, ["index.ts", "package.json", "test.ts"]);
    assert_eq!(files[0].change, "added");
    assert!(files[0].added > 5_000 && files[0].removed == 0 && !files[0].binary);
    for f in &files {
        let chunk = app
            .diff_chunk(of.clone(), digest.clone(), f.first_chunk)
            .await
            .unwrap();
        let header = format!("+++ b/{}", f.shown);
        assert!(chunk.iter().any(|r| r.text == header), "{header}");
    }

    // A spool that is gone is made again.
    std::fs::remove_dir_all(dir.path().join("cache/diffs")).unwrap();
    assert_eq!(all_rows(&app, &card.id).await, rows);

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
    let inbox = inbox_until(&app, "the approval", |i| i.approvals().len() == 1).await;
    assert_eq!(inbox.reviews().len(), 1);
    let after = app
        .with_agent(async |a| a.extensions().debug_proposal_reads())
        .await
        .unwrap();
    assert_eq!(after, reads, "proposals read again on an approval change");
}

#[tokio::test]
async fn a_file_the_app_died_comparing_is_compared_again_when_asked() {
    let dir = tempfile::tempdir().unwrap();
    let server = model(&[Turn::Propose]).await;
    // Big enough to be guarded.
    write_draft(dir.path(), "1.0.0", "Hello", &"\n".repeat(290_000), &[]);
    let app = running(dir.path(), &server).await;
    let index = std::fs::read(draft_dir(dir.path()).join("index.ts")).unwrap();
    app.with_agent(async |a| a.extensions().debug_mark_diff("index.ts", &index))
        .await
        .unwrap();
    let card = propose(&app).await;
    assert_eq!(card.ui.diff_unreadable, 1);
    let rows = all_rows(&app, &card.id).await;
    assert!(
        rows.iter().any(|r| r.kind == "closed"
            && r.text
                .starts_with("PiDroid closed while comparing this file: index.ts, ")),
        "{:?}",
        rows.first()
    );

    let of = diff_of_review(&card.id);
    app.retry_diff(of.clone(), card.ui.diff_digest.clone())
        .await
        .unwrap();
    let inbox = inbox_until(&app, "the card to follow", |i| {
        i.reviews().first().is_some_and(|r| r.diff_unreadable == 0)
    })
    .await;
    assert!(inbox.reviews()[0].diff_rows > 290_000);
    let rows = all_rows(&app, &card.id).await;
    assert!(rows.iter().all(|r| r.kind != "closed"));
    // An answer to the card as it was before the retry is not taken: it showed other rows.
    let e = app
        .answer_ask(
            &card.id,
            Answer::Review {
                accept: true,
                card_digest: card.ui.card_digest.clone(),
            },
        )
        .await
        .unwrap_err();
    assert!(e.to_string().contains("changed since you saw it"), "{e}");
    assert_eq!(
        std::fs::read_dir(dir.path().join("diff-guard"))
            .unwrap()
            .count(),
        0
    );

    // It dies while the diff is made again for the screen: the card says so too.
    app.with_agent(async |a| a.extensions().debug_mark_diff("index.ts", &index))
        .await
        .unwrap();
    std::fs::remove_dir_all(dir.path().join("cache/diffs")).unwrap();
    app.diff_summary(of.clone()).await.unwrap();
    inbox_until(&app, "the card to count it", |i| {
        i.reviews().first().is_some_and(|r| r.diff_unreadable == 1)
    })
    .await;

    // The card counts a file left out, and the spool has it compared: opening the diff brings the card up to date,
    // whether the spool has to be made or is there already.
    let spool = dir.path().join("cache/diffs").join(&card.ui.diff_digest);
    let guard = dir.path().join("diff-guard");
    let forget = || {
        for marker in std::fs::read_dir(&guard).unwrap() {
            std::fs::remove_file(marker.unwrap().path()).unwrap();
        }
    };
    let counts = |n| {
        inbox_until(&app, "the card to follow", move |i| {
            i.reviews().first().is_some_and(|r| r.diff_unreadable == n)
        })
    };
    let left_out = std::fs::read(&spool).unwrap();
    forget();
    std::fs::remove_file(&spool).unwrap();
    app.diff_summary(of.clone()).await.unwrap();
    counts(0).await;
    let compared = std::fs::read(&spool).unwrap();
    std::fs::write(&spool, left_out).unwrap();
    app.diff_summary(of.clone()).await.unwrap();
    counts(1).await;
    std::fs::write(&spool, compared).unwrap();
    app.diff_summary(of.clone()).await.unwrap();
    counts(0).await;

    // A diff that was replaced is not retried.
    assert!(app.retry_diff(of, "0".repeat(64)).await.is_err());
}

#[tokio::test]
async fn a_diff_that_is_not_the_cards_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let server = model(&[Turn::Propose]).await;
    let (app, card) = long_proposal(dir.path(), &server).await;
    let replaced = "This change was replaced. Go back to the card.";
    let of = diff_of_review(&card.id);
    let stale = "0".repeat(64);
    let e = app
        .diff_files(of.clone(), stale.clone(), 0)
        .await
        .unwrap_err();
    assert!(e.to_string().contains(replaced), "{e}");
    let e = app.diff_chunk(of.clone(), stale, 0).await.unwrap_err();
    assert!(e.to_string().contains(replaced), "{e}");
    let e = app.diff_summary(diff_of_review("gone")).await.unwrap_err();
    assert!(e.to_string().contains(replaced), "{e}");
    let other = UiDiffOf {
        kind: "skill_proposal".into(),
        ..of.clone()
    };
    assert!(app.diff_summary(other).await.is_err());
    assert!(app
        .diff_chunk(of, card.ui.diff_digest.clone(), -1)
        .await
        .unwrap()
        .is_empty());
}

/// The next comparisons of the app's cards wait until the sender sends or is dropped; `true` comes on the receiver as
/// each starts waiting.
async fn hold_comparisons(app: &App) -> (mpsc::Sender<()>, mpsc::Receiver<()>) {
    let (release, held) = mpsc::channel::<()>();
    let (started, waiting) = mpsc::channel();
    let held = std::sync::Mutex::new(held);
    on_diff_build(app, move || {
        let _ = started.send(());
        // Bounded, so that a failing test ends.
        let _ = held.lock().unwrap().recv_timeout(Duration::from_secs(20));
    })
    .await;
    (release, waiting)
}

async fn on_diff_build(app: &App, hook: impl Fn() + Send + Sync + 'static) {
    app.with_agent(async |a| a.extensions().debug_on_diff_build(Some(Arc::new(hook))))
        .await
        .unwrap();
}

async fn until_waiting(waiting: mpsc::Receiver<()>) -> mpsc::Receiver<()> {
    tokio::task::spawn_blocking(move || {
        waiting
            .recv_timeout(Duration::from_secs(10))
            .expect("a comparison");
        waiting
    })
    .await
    .unwrap()
}

#[tokio::test]
async fn a_review_dismissed_while_its_diff_is_made_again_reads_as_replaced() {
    let dir = tempfile::tempdir().unwrap();
    let server = model(&[Turn::Propose]).await;
    let (app, card) = long_proposal(dir.path(), &server).await;
    let store = app
        .with_agent(async |a| a.extensions().clone())
        .await
        .unwrap();
    std::fs::remove_dir_all(dir.path().join("cache/diffs")).unwrap();
    let id = card.id.clone();
    on_diff_build(&app, move || store.reject(&id).unwrap()).await;
    let e = app
        .diff_summary(diff_of_review(&card.id))
        .await
        .unwrap_err();
    let replaced = "This change was replaced. Go back to the card.";
    assert!(e.to_string().contains(replaced), "{e}");
    assert_eq!(spools(dir.path()), Vec::<String>::new());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_diff_being_made_holds_up_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let server = model(&[Turn::Propose]).await;
    let (app, card) = long_proposal(dir.path(), &server).await;
    std::fs::remove_dir_all(dir.path().join("cache/diffs")).unwrap();
    let (release, waiting) = hold_comparisons(&app).await;
    let reading = tokio::spawn({
        let (app, of) = (app.clone(), diff_of_review(&card.id));
        async move { app.diff_summary(of).await }
    });
    let _waiting = until_waiting(waiting).await;
    // Closing the agent takes the slot every reader of it holds.
    tokio::time::timeout(Duration::from_secs(10), app.shutdown())
        .await
        .expect("shut down while a diff is compared")
        .unwrap();
    drop(release);
    let _ = reading.await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn the_inbox_does_not_wait_for_a_card_to_be_compared_again() {
    let dir = tempfile::tempdir().unwrap();
    let server = model(&[Turn::Propose, Turn::Propose]).await;
    write_draft(dir.path(), "1.0.0", "Hello", "", &[]);
    let app = running(dir.path(), &server).await;
    let first = propose(&app).await;
    answer(&app, &first.id, true).await.unwrap();
    write_draft(dir.path(), "1.1.0", "Howdy", "", &[]);
    let card = propose(&app).await;
    assert!(card.diff.contains("-"), "{}", card.diff);

    let (release, waiting) = hold_comparisons(&app).await;
    // The card compares with a version that is now turned off: it is made again.
    within("off", app.set_extension_active("greeter".into(), None))
        .await
        .unwrap();
    let waiting = until_waiting(waiting).await;
    app.with_agent(async |a| {
        let v = gate(a, "t1", json!([{"verb": "write", "path": "/fs/files/a"}])).await;
        assert_eq!(v["verdict"], "ask", "{v}");
    })
    .await
    .unwrap();
    inbox_until(&app, "the approval", |i| i.approvals().len() == 1).await;

    // Answering the card as it was compares it again itself, holding nothing either.
    let answering = tokio::spawn({
        let (app, id) = (app.clone(), card.id.clone());
        let answer = Answer::Review {
            accept: true,
            card_digest: card.ui.card_digest.clone(),
        };
        async move { app.answer_ask(&id, answer).await }
    });
    let _waiting = until_waiting(waiting).await;
    tokio::time::timeout(Duration::from_secs(10), app.shutdown())
        .await
        .expect("shut down while a card is compared")
        .unwrap();
    drop(release);
    let e = answering.await.unwrap().unwrap_err();
    assert!(e.to_string().contains("changed since you saw it"), "{e}");
}

#[tokio::test]
async fn a_proposal_that_cannot_be_staged_leaves_no_spool() {
    let dir = tempfile::tempdir().unwrap();
    let server = model(&[Turn::Propose]).await;
    write_draft(dir.path(), "1.0.0", "Hello", "", &[]);
    let app = running(dir.path(), &server).await;
    let card = propose(&app).await;
    answer(&app, &card.id, true).await.unwrap();
    assert_eq!(spools(dir.path()), Vec::<String>::new());

    write_draft(dir.path(), "1.0.0", "Howdy", "", &[]);
    let draft = draft_dir(dir.path());
    let files = ["package.json", "index.ts", "test.ts"]
        .into_iter()
        .map(|f| (f.to_string(), std::fs::read(draft.join(f)).unwrap()))
        .collect();
    let snap = Snapshot { files };
    let report = TestReport {
        passed: vec!["greets".into()],
        failed: vec![],
        passed_count: 1,
        failed_count: 0,
        ms: 1,
    };
    let store = app
        .with_agent(async |a| a.extensions().clone())
        .await
        .unwrap();
    let e = pidroid_core::ext::propose(&store, &snap, &report, None).unwrap_err();
    assert!(e.contains("already installed"), "{e}");
    assert_eq!(spools(dir.path()), Vec::<String>::new());
}

#[tokio::test]
async fn an_ended_review_leaves_no_spool() {
    for accept in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let server = model(&[Turn::Propose]).await;
        let (app, card) = long_proposal(dir.path(), &server).await;
        assert_eq!(
            spools(dir.path()),
            std::slice::from_ref(&card.ui.diff_digest)
        );
        answer(&app, &card.id, accept).await.unwrap();
        assert_eq!(spools(dir.path()), Vec::<String>::new(), "{accept}");
    }
}

#[tokio::test]
async fn a_start_removes_spools_and_rebuilds_a_card_without_a_diff_digest() {
    let dir = tempfile::tempdir().unwrap();
    let server = model(&[Turn::Propose]).await;
    let (app, card) = long_proposal(dir.path(), &server).await;
    within("close", app.shutdown()).await.unwrap();
    drop(app);
    std::fs::write(dir.path().join("cache/diffs/left-over"), "x").unwrap();
    // A card as a release without paged diffs stored it.
    policy_sql(
        dir.path(),
        "UPDATE reviews SET card_json = json_set(json_remove(card_json, '$.preview', '$.diff_rows', \
         '$.diff_digest', '$.diff_unreadable'), '$.diff', '+old', '$.diff_truncated', 0);",
    );
    let app = running(dir.path(), &server).await;
    let inbox = inbox_until(&app, "the rebuilt card", |i| i.reviews().len() == 1).await;
    let ui = &inbox.reviews()[0];
    assert_eq!(ui.diff_digest, card.ui.diff_digest);
    assert_eq!(ui.preview, card.ui.preview);
    assert_eq!(
        spools(dir.path()),
        std::slice::from_ref(&card.ui.diff_digest)
    );
}

#[tokio::test]
async fn a_diff_that_cannot_be_stored_leaves_a_card_that_answers() {
    let dir = tempfile::tempdir().unwrap();
    let server = model(&[Turn::Propose]).await;
    write_draft(dir.path(), "1.0.0", "Hello", "", &[]);
    let app = running(dir.path(), &server).await;
    // Where the spools go, there is a file.
    std::fs::create_dir_all(dir.path().join("cache")).unwrap();
    std::fs::write(dir.path().join("cache/diffs"), "").unwrap();
    let card = propose(&app).await;
    let message = "Not enough storage to show this diff.";
    assert_eq!(card.ui.preview.len(), 1);
    assert_eq!(card.ui.preview[0].text, message);
    assert_eq!(card.ui.diff_unreadable, 3);
    let e = app
        .diff_summary(diff_of_review(&card.id))
        .await
        .unwrap_err();
    assert!(e.to_string().contains(message), "{e}");
    // With room for it, the card's diff is made when it is asked for.
    std::fs::remove_file(dir.path().join("cache/diffs")).unwrap();
    let rows = all_rows(&app, &card.id).await;
    assert!(rows.iter().any(|r| r.text == "+++ b/index.ts"), "{rows:?}");
    answer(&app, &card.id, true).await.unwrap();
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
    within("answer", answer(&app, card.id.clone(), false))
        .await
        .unwrap();
    inbox_until(&app, "the card gone", |i| i.reviews().is_empty()).await;
    assert_eq!(std::fs::read_dir(&staging).unwrap().count(), 0);
    assert!(app.extensions().await.unwrap().is_empty());
    let rejected: Vec<_> = app
        .activity(None, 100)
        .await
        .unwrap()
        .into_iter()
        .filter(|r| r.kind == "ExtensionRejected")
        .collect();
    assert_eq!(rejected.len(), 1, "{rejected:?}");
    // Answered once: a second answer finds nothing.
    assert!(answer(&app, card.id, true).await.is_err());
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
    assert!(inbox.reviews().is_empty(), "{inbox:?}");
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
    assert!(inbox.reviews().is_empty(), "{inbox:?}");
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
    assert!(inbox.reviews().is_empty(), "{inbox:?}");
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
    within("answer", answer(&app, card.id, true)).await.unwrap();
    inbox_until(&app, "the card gone", |i| i.reviews().is_empty()).await;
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
    // An extension proposal is applied by `ExtensionStore::place`, which only the review kind calls, after
    // `App::answer_ask` moved it to applying. `GenerationStore` (PiDroid's own JS overlay generations) has an
    // `install` of its own, whose callers must import that type.
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let (mut placers, mut appliers, mut answerers, mut gen_callers) =
        (vec![], vec![], vec![], vec![]);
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
        if text.contains(".place(&") {
            placers.push(rel.clone());
        }
        if text.contains("carry_out(&") {
            appliers.push(rel.clone());
        }
        if text.contains(".answer_ask(") {
            answerers.push(rel.clone());
        }
        if text.contains("GenerationStore")
            && (text.contains(".install(") || text.contains(".activate("))
        {
            gen_callers.push(rel);
        }
    }
    assert_eq!(placers, ["ext/review.rs"]);
    assert_eq!(appliers, ["ui/review.rs"]);
    answerers.sort();
    // The bridge, a tap inside a dialog, and an approval notification's action.
    assert_eq!(answerers, ["jni/mod.rs", "ui/api/approval.rs", "ui/app.rs"]);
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
    within("answer", answer(&app, card.id, true)).await.unwrap();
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
    let card = proposals(&app, 1).await.remove(0);
    assert_eq!(card.name, "ask-before-sharing");
    within("answer", answer(&app, card.id.clone(), true))
        .await
        .unwrap();
    inbox_until(&app, "the card gone", |i| i.reviews().is_empty()).await;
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

const INSTALLED: &str =
    "The user installed extension greeter 1.0.0, which you proposed. It is now active.";
const UPDATED: &str =
    "The user updated extension greeter to 1.0.1, which you proposed. It is now active.";

/// Install tells the conversation that proposed it, as Dismiss does: a line in the feed, and the text once in the next
/// request. An update says so.
#[tokio::test]
async fn install_tells_the_proposing_conversation() {
    let dir = tempfile::tempdir().unwrap();
    write_draft(dir.path(), "1.0.0", "Hello", "", &[]);
    let server = model(&[Turn::Propose, Turn::Say, Turn::Propose, Turn::Say]).await;
    let app = running(dir.path(), &server).await;
    let card = propose(&app).await;
    let before = server.requests().len();
    answer(&app, card.id, true).await.unwrap();
    until("the note line", || {
        note_lines(&app) == ["You installed greeter 1.0.0."]
    })
    .await;
    assert_eq!(server.requests().len(), before, "the note starts no turn");
    within("submit", app.submit_text("go on", vec![]))
        .await
        .unwrap();
    assert_eq!(said(&server, before, INSTALLED), 1);

    write_draft(dir.path(), "1.0.1", "Hi", "", &[]);
    let update = propose(&app).await;
    answer(&app, update.id, true).await.unwrap();
    until("the update's line", || {
        note_lines(&app)
            == [
                "You installed greeter 1.0.0.",
                "You updated greeter to 1.0.1.",
            ]
    })
    .await;
    let before = server.requests().len();
    within("submit", app.submit_text("go on", vec![]))
        .await
        .unwrap();
    // The provider keeps the thread, so a request holds only what it has not been sent.
    assert_eq!(said(&server, before, UPDATED), 1);
    assert_eq!(said(&server, before, INSTALLED), 0);
}

/// Dismissing an update says it was one.
#[tokio::test]
async fn dismissing_an_update_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let server = model(&[Turn::Propose, Turn::Propose, Turn::Say]).await;
    let (app, update) = update_waiting(dir.path(), &server).await;
    answer(&app, update.id, false).await.unwrap();
    until("the note line", || {
        note_lines(&app)
            == [
                "You installed greeter 1.0.0.",
                "You dismissed greeter 1.0.1.",
            ]
    })
    .await;
    let before = server.requests().len();
    within("submit", app.submit_text("go on", vec![]))
        .await
        .unwrap();
    let told = "The user dismissed your proposal to update extension greeter to 1.0.1. It was not installed.";
    assert_eq!(said(&server, before, told), 1);
}

const DISMISSED: &str =
    "The user dismissed your proposal to install extension greeter 1.0.0. It was not installed.";

/// Dismiss tells the conversation that proposed it: a line in the feed, and the text once in the next request. The
/// note starts no turn, and stays said once after a restart.
#[tokio::test]
async fn dismiss_tells_the_proposing_conversation() {
    let dir = tempfile::tempdir().unwrap();
    write_draft(dir.path(), "1.0.0", "Hello", "", &[]);
    let server = model(&[Turn::Propose, Turn::Say, Turn::Say]).await;
    let app = running(dir.path(), &server).await;
    let card = propose(&app).await;
    let before = server.requests().len();
    answer(&app, card.id, false).await.unwrap();
    until("the note line", || {
        note_lines(&app) == ["You dismissed greeter 1.0.0."]
    })
    .await;
    assert_eq!(server.requests().len(), before, "the note starts no turn");
    within("submit", app.submit_text("go on", vec![]))
        .await
        .unwrap();
    assert_eq!(server.requests().len(), before + 1);
    assert_eq!(said(&server, before, DISMISSED), 1);

    within("shutdown", app.shutdown()).await.unwrap();
    assert_eq!(count(dir.path(), "SELECT COUNT(*) FROM review_notes"), 0);
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    within("submit", app.submit_text("and again", vec![]))
        .await
        .unwrap();
    assert_eq!(said(&server, before + 1, DISMISSED), 1);
    assert_eq!(note_lines(&app), ["You dismissed greeter 1.0.0."]);
}

/// A note the last process stored and did not deliver arrives after the next start, and one whose conversation is gone
/// is dropped.
#[tokio::test]
async fn undelivered_notes_arrive_after_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let server = model(&[Turn::Say, Turn::Say]).await;
    let app = running(dir.path(), &server).await;
    within("submit", app.submit_text("hello", vec![]))
        .await
        .unwrap();
    let conversation = app.watch_conversation().borrow().conversation_id.clone();
    within("shutdown", app.shutdown()).await.unwrap();
    policy_sql(
        dir.path(),
        &format!(
            "INSERT INTO review_notes VALUES ('review-a', '{conversation}', 'kept for you', 'A line.'), \
             ('review-b', '999999', 'for nobody', '');"
        ),
    );
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    until("both notes settled", || {
        count(dir.path(), "SELECT COUNT(*) FROM review_notes") == 0
    })
    .await;
    within("submit", app.submit_text("go on", vec![]))
        .await
        .unwrap();
    assert_eq!(said(&server, 1, "kept for you"), 1);
    assert_eq!(said(&server, 1, "for nobody"), 0);
}

#[tokio::test]
async fn newer_proposal_replaces_the_waiting_one() {
    let dir = tempfile::tempdir().unwrap();
    write_draft(dir.path(), "1.0.0", "Hello", "", &[]);
    let server = model(&[Turn::Propose, Turn::Propose, Turn::Propose]).await;
    let app = running(dir.path(), &server).await;
    let first = propose(&app).await;
    assert!(!first.ui.replaced);
    write_draft(dir.path(), "1.0.1", "Hi", "", &[]);
    within("submit", app.submit_text("propose it", vec![]))
        .await
        .unwrap();
    inbox_until(&app, "the newer card", |i| {
        i.reviews().len() == 1 && i.reviews()[0].id != first.id
    })
    .await;
    let second = proposals(&app, 1).await.remove(0);
    assert_eq!(second.version, "1.0.1");
    assert!(second.ui.replaced);
    assert_eq!(staged_dirs(dir.path()), 1);
    let err = answer(&app, first.id, true).await.unwrap_err();
    assert!(err.contains("already answered or replaced"), "{err}");

    // A newer one that fails its tests leaves this one waiting.
    write_draft(dir.path(), "1.0.2", "Hey", "", &[]);
    write_test(dir.path(), &GREETER_TEST.replace("Hello", "Bye"));
    within("submit", app.submit_text("propose it", vec![]))
        .await
        .unwrap();
    assert!(last_result(&app).await.starts_with("The tests failed"));
    let still = proposals(&app, 1).await.remove(0);
    assert_eq!(
        (still.id.clone(), still.version.clone()),
        (second.id.clone(), "1.0.1".into())
    );
    assert_eq!(staged_dirs(dir.path()), 1);
    answer(&app, second.id, true).await.unwrap();
    assert_eq!(
        app.extensions().await.unwrap()[0].active.as_deref(),
        Some("1.0.1")
    );
}

/// An app with greeter 1.0.0 installed and its update to 1.0.1 waiting.
async fn update_waiting(dir: &Path, server: &ScriptedServer) -> (Arc<App>, Proposal) {
    write_draft(dir, "1.0.0", "Hello", "", &[]);
    let app = running(dir, server).await;
    let card = propose(&app).await;
    answer(&app, card.id, true).await.unwrap();
    write_draft(dir, "1.0.1", "Hi", "", &[]);
    let update = propose(&app).await;
    (app, update)
}

#[tokio::test]
async fn deleting_the_extension_withdraws_its_update() {
    let dir = tempfile::tempdir().unwrap();
    let server = model(&[Turn::Propose, Turn::Propose, Turn::Say]).await;
    let (app, update) = update_waiting(dir.path(), &server).await;
    within("delete", app.delete_extension("greeter".into(), None))
        .await
        .unwrap();
    proposals(&app, 0).await;
    assert_eq!(staged_dirs(dir.path()), 0);
    let notices = notices_of(&app, NoticeKind::ReviewWithdrawn).await;
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert_eq!(notices[0]["name"], "greeter");
    assert_eq!(notices[0]["version"], "1.0.1");
    let inbox = inbox_until(&app, "the notice", |i| {
        i.notices.iter().any(|n| n.kind == "ReviewWithdrawn")
    })
    .await;
    let notice = &inbox.notices[0];
    assert_eq!(notice.title, "A proposal was withdrawn");
    assert_eq!(
        notice.body,
        "The proposal for the extension greeter 1.0.1 was withdrawn: The version of greeter it would update is no \
         longer installed."
    );
    assert!(answer(&app, update.id, true).await.is_err());
    until("the note delivered", || {
        count(dir.path(), "SELECT COUNT(*) FROM review_notes") == 0
    })
    .await;
    let before = server.requests().len();
    within("submit", app.submit_text("go on", vec![]))
        .await
        .unwrap();
    assert_eq!(
        said(
            &server,
            before,
            "Your proposal to update extension greeter to 1.0.1 was withdrawn: "
        ),
        1
    );
}

/// What the card says of an extension that is turned off.
fn off_line(p: &Proposal) -> Option<String> {
    let section = p.ui.sections.iter().find(|s| s.key == "off")?;
    Some(section.lines[0].text.clone())
}

#[tokio::test]
async fn turning_the_extension_off_keeps_the_card() {
    let dir = tempfile::tempdir().unwrap();
    let server = model(&[Turn::Propose, Turn::Propose]).await;
    let (app, update) = update_waiting(dir.path(), &server).await;
    assert_eq!(changes(&update)[0].2, "same");
    assert_eq!(off_line(&update), None);
    within("off", app.set_extension_active("greeter".into(), None))
        .await
        .unwrap();
    // Built again: with the extension off, turning it on grants all of it.
    inbox_until(&app, "the rebuilt card", |i| {
        i.reviews().len() == 1 && i.reviews()[0].sections[0].key == "off"
    })
    .await;
    let rebuilt = proposals(&app, 1).await.remove(0);
    assert_eq!(rebuilt.id, update.id);
    assert_eq!(rebuilt.previous, None);
    // The user has it: still an update, and the card says it is off.
    assert_eq!(rebuilt.ui.title, "Update greeter 1.0.0 → 1.0.1?");
    assert_eq!(
        off_line(&rebuilt).as_deref(),
        Some("greeter is turned off. Installing this update turns it on.")
    );
    assert!(
        rebuilt
            .diff
            .starts_with("(Compared with 1.0.0, which is installed but off.)\n"),
        "{}",
        rebuilt.diff
    );
    assert_eq!(changes(&rebuilt)[0].2, "added");
    // An answer to the card as it was before is an answer to something else, a no as much as a yes.
    assert_ne!(rebuilt.ui.card_digest, update.ui.card_digest);
    for accept in [true, false] {
        let stale = Answer::Review {
            accept,
            card_digest: update.ui.card_digest.clone(),
        };
        let refused = within("the stale answer", app.answer_ask(&update.id, stale)).await;
        assert_eq!(
            refused.unwrap_err().to_string(),
            "invalid: This proposal changed since you saw it. Look at it again."
        );
    }
    let after = proposals(&app, 1).await.remove(0);
    assert_eq!(after.ui, rebuilt.ui);
    assert_eq!(rebuilt.tests, update.tests);
    assert_eq!(rebuilt.call_id, update.call_id);
    assert!(notices_of(&app, NoticeKind::ReviewWithdrawn)
        .await
        .is_empty());
    answer(&app, rebuilt.id, true).await.unwrap();
    assert_eq!(
        app.extensions().await.unwrap()[0].active.as_deref(),
        Some("1.0.1")
    );
    // Off or not, it was an update.
    until("the update's line", || {
        note_lines(&app).last().map(String::as_str) == Some("You updated greeter to 1.0.1.")
    })
    .await;
}

/// A death while applying leaves the row `applying`; the next start settles it.
#[tokio::test]
async fn a_review_left_applying_is_settled_at_the_next_start() {
    let dir = tempfile::tempdir().unwrap();
    let server = model(&[Turn::Propose, Turn::Propose]).await;
    let (app, update) = update_waiting(dir.path(), &server).await;
    within("shutdown", app.shutdown()).await.unwrap();
    policy_sql(dir.path(), "UPDATE asks SET state = 'answered';");
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    inbox_until(&app, "back to waiting", |i| {
        i.reviews()
            .iter()
            .any(|r| !r.applying && r.reason.is_some())
    })
    .await;
    let card = proposals(&app, 1).await.remove(0);
    assert_eq!(card.id, update.id);
    assert_eq!(
        card.ui.reason.as_deref(),
        Some("PiDroid stopped while installing this.")
    );
    assert!(card.ui.can_retry && !card.ui.blocked);

    // Died between the install and the activation: the inactive version goes, and the card stays.
    within("shutdown", app.shutdown()).await.unwrap();
    let saved = keep_review(dir.path(), &card.id);
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    within(
        "install",
        app.with_agent(async |a| a.extensions().install(&card.id).map(drop)),
    )
    .await
    .unwrap()
    .unwrap();
    within("shutdown", app.shutdown()).await.unwrap();
    saved.restore_applying();
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    inbox_until(&app, "waiting again", |i| {
        i.reviews().iter().any(|r| !r.applying)
    })
    .await;
    until("the inactive version removed", || {
        !dir.path().join("vfs/extensions/greeter/1.0.1").exists()
    })
    .await;
    let exts = app.extensions().await.unwrap();
    assert_eq!(exts[0].active.as_deref(), Some("1.0.0"));
    assert_eq!(exts[0].versions.len(), 1);

    // Died after the activation, before the review ended: it is over, and the conversation is told once, however
    // often PiDroid starts.
    within("shutdown", app.shutdown()).await.unwrap();
    let saved = keep_review(dir.path(), &card.id);
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    within(
        "install",
        app.with_agent(async |a| {
            a.extensions().install(&card.id).unwrap();
            a.activate("greeter", "1.0.1").await.unwrap();
        }),
    )
    .await
    .unwrap();
    within("shutdown", app.shutdown()).await.unwrap();
    saved.restore_applying();
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    until("the row gone", || {
        count(dir.path(), "SELECT COUNT(*) FROM reviews") == 0
    })
    .await;
    proposals(&app, 0).await;
    assert_eq!(staged_dirs(dir.path()), 0);
    assert_eq!(
        app.extensions().await.unwrap()[0].active.as_deref(),
        Some("1.0.1")
    );
    let told = [
        "You installed greeter 1.0.0.",
        "You updated greeter to 1.0.1.",
    ];
    until("the note line", || note_lines(&app) == told).await;
    within("shutdown", app.shutdown()).await.unwrap();
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    until("no note left", || {
        count(dir.path(), "SELECT COUNT(*) FROM review_notes") == 0
    })
    .await;
    assert_eq!(note_lines(&app), told);
}

/// A review's row and staged files, kept to put back as a process that died while applying would have left them.
struct KeptReview {
    dir: PathBuf,
    id: String,
    files: tempfile::TempDir,
}

fn keep_review(dir: &Path, id: &str) -> KeptReview {
    let files = tempfile::tempdir().unwrap();
    copy_tree(&dir.join("ext-staging").join(id), files.path());
    policy_sql(
        dir,
        "CREATE TABLE kept_review AS SELECT * FROM reviews; CREATE TABLE kept_ask AS SELECT * FROM asks;",
    );
    KeptReview {
        dir: dir.to_path_buf(),
        id: id.to_owned(),
        files,
    }
}

impl KeptReview {
    fn restore_applying(self) {
        copy_tree(
            self.files.path(),
            &self.dir.join("ext-staging").join(&self.id),
        );
        policy_sql(
            &self.dir,
            "DELETE FROM reviews; INSERT INTO reviews SELECT * FROM kept_review; DROP TABLE kept_review; \
             DELETE FROM asks; INSERT INTO asks SELECT * FROM kept_ask; DROP TABLE kept_ask; \
             UPDATE asks SET state = 'answered';",
        );
    }
}

fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

/// A proposal 2.5.0 left waiting is a waiting review, whose card the next start builds again, in the same conversation
/// and under the same call.
#[tokio::test]
async fn a_2_5_0_proposal_gets_its_card_again() {
    let dir = tempfile::tempdir().unwrap();
    let server = model(&[Turn::Propose]).await;
    write_draft(dir.path(), "1.0.0", "Hello", "", &[]);
    let app = running(dir.path(), &server).await;
    let card = propose(&app).await;
    within("shutdown", app.shutdown()).await.unwrap();
    as_2_5_0(&dir.path().join("policy/policy.db"));
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    let again = proposals(&app, 1).await.remove(0);
    assert_eq!(again.id, card.id);
    assert_eq!(again.conversation_id, card.conversation_id);
    assert!(again.conversation_id.is_some());
    assert_eq!(again.call_id, card.call_id);
    assert_eq!(again.created_ms, card.created_ms);
    assert!(again.ui.reason.is_none() && !again.ui.blocked && !again.ui.replaced);
    assert_passed(&again.tests, 1);
    assert_eq!(again.digest12, card.digest12);
    answer(&app, again.id, true).await.unwrap();
    assert_eq!(
        app.extensions().await.unwrap()[0].active.as_deref(),
        Some("1.0.0")
    );
}

/// One whose tests fail on this build shows why, cannot be applied, and can be dismissed. The assistant is told once,
/// however often PiDroid starts.
#[tokio::test]
async fn a_2_5_0_proposal_that_fails_now_is_blocked() {
    let dir = tempfile::tempdir().unwrap();
    let server = model(&[Turn::Propose, Turn::Say, Turn::Say]).await;
    write_draft(dir.path(), "1.0.0", "Hello", "", &[]);
    let app = running(dir.path(), &server).await;
    let card = propose(&app).await;
    within("shutdown", app.shutdown()).await.unwrap();
    as_2_5_0(&dir.path().join("policy/policy.db"));
    // The staged snapshot and its pin change together: tests that fail now.
    let staged = dir.path().join("ext-staging").join(&card.id);
    std::fs::write(staged.join("test.ts"), GREETER_TEST.replace("Hello", "Bye")).unwrap();
    let digest: String = read_draft(&staged)
        .unwrap()
        .digest()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    policy_sql(
        dir.path(),
        &format!("UPDATE ext_proposals SET digest = '{digest}';"),
    );
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    inbox_until(&app, "the blocked card", |i| {
        i.reviews().iter().any(|r| r.blocked)
    })
    .await;
    let blocked = proposals(&app, 1).await.remove(0);
    let reason = blocked.ui.reason.clone().unwrap();
    let says = "This can't be installed as it is. Ask the assistant to fix it and propose it again. The new \
                proposal replaces this one.\n\nIts tests fail on this version of PiDroid (1 of 1):";
    assert!(reason.starts_with(says), "{reason}");
    assert!(!blocked.ui.can_retry);
    assert_eq!(blocked.tests, "failed");
    assert!(answer(&app, blocked.id.clone(), true).await.is_err());
    let told = "Your proposal to install extension greeter 1.0.0 can no longer be installed. ";
    let delivered = || count(dir.path(), "SELECT COUNT(*) FROM review_notes") == 0;
    until("told", delivered).await;
    let before = server.requests().len();
    within("submit", app.submit_text("go on", vec![]))
        .await
        .unwrap();
    assert_eq!(said(&server, before, told), 1);

    within("shutdown", app.shutdown()).await.unwrap();
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    inbox_until(&app, "the card again", |i| {
        i.reviews().iter().any(|r| r.blocked)
    })
    .await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    within("submit", app.submit_text("and again", vec![]))
        .await
        .unwrap();
    assert_eq!(said(&server, before + 1, told), 1, "told once");
    answer(&app, blocked.id, false).await.unwrap();
    proposals(&app, 0).await;
    assert_eq!(staged_dirs(dir.path()), 0);
}

/// A proposal cut off while being prepared is dropped at the next start: its tool call ended interrupted.
#[tokio::test]
async fn a_review_left_preparing_is_dropped_at_the_next_start() {
    let dir = tempfile::tempdir().unwrap();
    write_draft(dir.path(), "1.0.0", "Hello", "", &[]);
    let server = model(&[Turn::Propose]).await;
    let app = running(dir.path(), &server).await;
    propose(&app).await;
    within("shutdown", app.shutdown()).await.unwrap();
    policy_sql(
        dir.path(),
        "UPDATE reviews SET preparing = 1, card_json = NULL; DELETE FROM asks;",
    );
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    until("the row gone", || {
        count(dir.path(), "SELECT COUNT(*) FROM reviews") == 0 && staged_dirs(dir.path()) == 0
    })
    .await;
    proposals(&app, 0).await;
}

/// An update from 2.5.0 whose installed version no longer passes: PiDroid turns that one off, and the waiting update,
/// which passes, keeps its card.
#[tokio::test]
async fn a_2_5_0_update_of_a_version_that_fails_its_retest_stays() {
    let dir = tempfile::tempdir().unwrap();
    let server = model(&[Turn::Propose, Turn::Propose]).await;
    let (app, update) = update_waiting(dir.path(), &server).await;
    within("shutdown", app.shutdown()).await.unwrap();
    as_2_5_0(&dir.path().join("policy/policy.db"));
    let installed = dir.path().join("vfs/extensions/greeter/1.0.0");
    std::fs::write(
        installed.join("test.ts"),
        GREETER_TEST.replace("Hello", "Bye"),
    )
    .unwrap();
    let digest: String = read_draft(&installed)
        .unwrap()
        .digest()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    policy_sql(
        dir.path(),
        &format!("UPDATE extensions SET digest = '{digest}', tests_stamp = 'older';"),
    );
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    let card = proposals(&app, 1).await.remove(0);
    assert_eq!(card.id, update.id);
    assert_eq!(app.extensions().await.unwrap()[0].active, None);
    assert!(
        !card.ui.blocked && card.ui.reason.is_none(),
        "{:?}",
        card.ui
    );
    assert!(
        card.diff
            .starts_with("(Compared with 1.0.0, which is installed but off.)\n"),
        "{}",
        card.diff
    );
    assert!(notices_of(&app, NoticeKind::ReviewWithdrawn)
        .await
        .is_empty());
    answer(&app, card.id, true).await.unwrap();
    assert_eq!(
        app.extensions().await.unwrap()[0].active.as_deref(),
        Some("1.0.1")
    );
}

/// A card that cannot be installed does not say installing turns the extension on.
#[tokio::test]
async fn a_blocked_update_of_an_off_extension_only_says_it_is_off() {
    let dir = tempfile::tempdir().unwrap();
    let server = model(&[Turn::Propose, Turn::Propose]).await;
    let (app, update) = update_waiting(dir.path(), &server).await;
    within("off", app.set_extension_active("greeter".into(), None))
        .await
        .unwrap();
    within("shutdown", app.shutdown()).await.unwrap();
    as_2_5_0(&dir.path().join("policy/policy.db"));
    let staged = dir.path().join("ext-staging").join(&update.id);
    std::fs::write(staged.join("test.ts"), GREETER_TEST.replace("Hello", "Bye")).unwrap();
    let digest: String = read_draft(&staged)
        .unwrap()
        .digest()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    policy_sql(
        dir.path(),
        &format!("UPDATE ext_proposals SET digest = '{digest}';"),
    );
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    inbox_until(&app, "the blocked card", |i| {
        i.reviews().iter().any(|r| r.blocked)
    })
    .await;
    let card = proposals(&app, 1).await.remove(0);
    assert_eq!(card.ui.title, "Update greeter 1.0.0 → 1.0.1?");
    assert_eq!(off_line(&card).as_deref(), Some("greeter is turned off."));
}

/// An update from 2.5.0 whose own tests fail on this build is told as an update.
#[tokio::test]
async fn a_blocked_update_says_it_is_one() {
    let dir = tempfile::tempdir().unwrap();
    let server = model(&[Turn::Propose, Turn::Propose, Turn::Say]).await;
    let (app, update) = update_waiting(dir.path(), &server).await;
    within("shutdown", app.shutdown()).await.unwrap();
    as_2_5_0(&dir.path().join("policy/policy.db"));
    let staged = dir.path().join("ext-staging").join(&update.id);
    std::fs::write(staged.join("test.ts"), GREETER_TEST.replace("Hello", "Bye")).unwrap();
    let digest: String = read_draft(&staged)
        .unwrap()
        .digest()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    policy_sql(
        dir.path(),
        &format!("UPDATE ext_proposals SET digest = '{digest}';"),
    );
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    inbox_until(&app, "the blocked card", |i| {
        i.reviews().iter().any(|r| r.blocked)
    })
    .await;
    until("told", || {
        count(dir.path(), "SELECT COUNT(*) FROM review_notes") == 0
    })
    .await;
    let before = server.requests().len();
    within("submit", app.submit_text("go on", vec![]))
        .await
        .unwrap();
    let told = "Your proposal to update extension greeter to 1.0.1 can no longer be installed. ";
    assert_eq!(said(&server, before, told), 1);
}

const ASKS: &str = "PiDroid asks for your review";
/// The title of a failed install that cannot be tried again.
const BLOCKED: &str = "greeter can't be installed";

/// The platform is told of a review when its card shows, and when the user dismissed it or it was withdrawn.
#[tokio::test]
async fn the_platform_is_told_of_a_review_until_it_ends() {
    let dir = tempfile::tempdir().unwrap();
    write_draft(dir.path(), "1.0.0", "Hello", "", &[]);
    let server = model(&[Turn::Propose, Turn::Propose, Turn::Propose]).await;
    let platform = RecordingPlatform::new();
    let app = running_on(dir.path(), &server, platform.clone()).await;
    let card = propose(&app).await;
    until_told(&platform, &[(format!("{}:0", card.id), ASKS)]).await;
    answer(&app, card.id, false).await.unwrap();
    until_told(&platform, &[]).await;

    let card = propose(&app).await;
    until_told(&platform, &[(format!("{}:0", card.id), ASKS)]).await;
    answer(&app, card.id, true).await.unwrap();
    until_told(&platform, &[]).await;
    write_draft(dir.path(), "1.0.1", "Hi", "", &[]);
    let update = propose(&app).await;
    until_told(&platform, &[(format!("{}:0", update.id), ASKS)]).await;
    within("delete", app.delete_extension("greeter".into(), None))
        .await
        .unwrap();
    until_told(&platform, &[]).await;
}

/// The user said yes and may have left: a failure is an alert of its own, not the one they saw.
#[tokio::test]
async fn a_failed_install_alerts_again() {
    let dir = tempfile::tempdir().unwrap();
    write_draft(
        dir.path(),
        "1.0.0",
        "Hello",
        &agent_only("throw new Error(\"boom at load\");"),
        &[],
    );
    let server = model(&[Turn::Propose]).await;
    let platform = RecordingPlatform::new();
    let app = running_on(dir.path(), &server, platform.clone()).await;
    let card = propose(&app).await;
    until_told(&platform, &[(format!("{}:0", card.id), ASKS)]).await;
    answer(&app, card.id.clone(), true).await.unwrap_err();
    until_told(&platform, &[(format!("{}:1", card.id), BLOCKED)]).await;
    answer(&app, card.id, false).await.unwrap();
    until_told(&platform, &[]).await;
}

/// A card prepared in the background after a start is told once it is there, and nothing waits for a stopped agent.
#[tokio::test]
async fn a_review_prepared_at_the_start_is_told() {
    let dir = tempfile::tempdir().unwrap();
    write_draft(dir.path(), "1.0.0", "Hello", "", &[]);
    let server = model(&[Turn::Propose]).await;
    let platform = RecordingPlatform::new();
    let app = running_on(dir.path(), &server, platform.clone()).await;
    let card = propose(&app).await;
    let told = [(format!("{}:0", card.id), ASKS)];
    until_told(&platform, &told).await;
    within("shutdown", app.shutdown()).await.unwrap();
    until_told(&platform, &[]).await;
    // 2.5.0's row has no card this build can show: the start prepares it.
    as_2_5_0(&dir.path().join("policy/policy.db"));
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    until_told(&platform, &told).await;
    within("shutdown", app.shutdown()).await.unwrap();
    until_told(&platform, &[]).await;
}
