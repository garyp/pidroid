//! The source-change card: `propose_source_change` stages a commit, **waits** for the candidate to be
//! built and smoke tested, and only a candidate that passed gets a card in the Inbox. The user's answer is recorded
//! (`source_install.rs` covers the install); a newer proposal replaces a pending one; an install is refused when the
//! installed source moved on after the card was made.

use crate::common;

use common::{commit_append, script, test_config, tool_calls_sse, within};

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use pidroid_core::app::{App, AppConfig, AppError, AppStatus};
use pidroid_core::jsbuild::{BaseManifest, GenMeta, GenerationStore, Overlay, SmokeResults};
use pidroid_core::runtime::{Message, SandboxError, SandboxJob, SandboxRuntime};
use pidroid_core::ui::api::types::{UiDiffLine, UiDiffOf, UiInbox, UiItemKind, UiReview};
use pidroid_core::ui::Answer;
use pidroid_core::waker::RecordingPlatform;
use serde_json::{json, Value};
use test_support::ScriptedServer;

/// A file of the base's `src/` that exists in every build.
const FILE: &str = "src/host.ts";
const HELLO: &str = include_str!("fixtures/anthropic_hello.sse");

/// The config of an app whose model is `server`.
fn repo_config(dir: &Path, server: &ScriptedServer) -> pidroid_core::agent::AgentConfig {
    let mut cfg = test_config(dir, &server.origin());
    // The proposals read PiDroid's repository, which the first start seeds.
    cfg.debug_skip_source_repo = false;
    // The close of an agent that waits only on the user is decided at once.
    cfg.debug_wake_recheck_ms = Some(200);
    cfg
}

/// An app whose model makes one tool call per turn, in order.
async fn start(
    dir: &Path,
    calls: Vec<(&'static str, Value)>,
    real_converter: bool,
) -> (Arc<App>, ScriptedServer) {
    let scripts = calls
        .iter()
        .flat_map(|c| {
            vec![
                script(&tool_calls_sse(std::slice::from_ref(c))),
                script(HELLO),
            ]
        })
        .collect();
    let server = ScriptedServer::start(vec![("/v1/messages", scripts)]).await;
    let mut cfg = repo_config(dir, &server);
    if real_converter {
        // The memoized converter answers every tree with the base build; a commit that does not build needs Rolldown.
        cfg.debug_js_pipeline = Some((
            Arc::new(pidroid_core::convert::ChildRunner::beside_current_exe()),
            Arc::new(pidroid_core::jsbuild::test_support::MemoCompiler),
        ));
    }
    let app = App::new(AppConfig::new(cfg, RecordingPlatform::new()));
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    (app, server)
}

async fn step(app: &App) -> String {
    within("submit", app.submit_text("go", vec![]))
        .await
        .unwrap();
    app.with_agent(async |a| {
        let out = a
            .debug_call("agent", "debugToolResults", "[]")
            .await
            .unwrap();
        serde_json::from_str::<Vec<String>>(&out).unwrap()
    })
    .await
    .unwrap()
    .pop()
    .expect("a tool result")
}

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

/// Commits `tail` appended to `FILE`.
fn commit_tail(dir: &Path, tail: &str) {
    commit_append(dir, FILE, tail);
}

fn source(i: &UiInbox) -> Option<&UiReview> {
    i.asks
        .iter()
        .filter_map(|a| a.review.as_ref())
        .find(|r| r.kind == "source")
}

async fn card(app: &App) -> UiReview {
    let inbox = inbox_until(app, "a source card", |i| source(i).is_some()).await;
    source(&inbox).unwrap().clone()
}

/// Answers `card` as the trusted UI does.
async fn answer(app: &App, card: &UiReview, accept: bool) -> Result<(), AppError> {
    let answer = Answer::Review {
        accept,
        card_digest: card.card_digest.clone(),
    };
    within("answer", app.answer_ask(&card.id, answer)).await
}

fn diff_of(id: &str) -> UiDiffOf {
    UiDiffOf {
        kind: "review".into(),
        id: id.into(),
        commit: None,
        path: None,
    }
}

/// Every row of the diff `card` names, chunk by chunk.
async fn rows(app: &App, card: &UiReview) -> Vec<UiDiffLine> {
    let of = diff_of(&card.id);
    let summary = app.diff_summary(of.clone()).await.unwrap();
    assert_eq!(summary.digest, card.diff_digest);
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

fn added(rows: &[UiDiffLine], text: &str) -> bool {
    rows.iter().any(|r| r.kind == "added" && r.text == text)
}

/// Every string of the card.
fn texts(card: &UiReview) -> Vec<String> {
    card.sections
        .iter()
        .chain(&card.notes)
        .flat_map(|s| {
            s.title
                .iter()
                .cloned()
                .chain(s.lines.iter().map(|l| l.text.clone()))
        })
        .collect()
}

/// The own-code review's (preparing, ask state), if there is one.
fn stored(dir: &Path) -> Option<(bool, Option<String>)> {
    let db = rusqlite::Connection::open(dir.join("policy/policy.db")).unwrap();
    db.query_row(
        "SELECT preparing, asks.state FROM reviews LEFT JOIN asks ON asks.kind = 'review' AND asks.id = reviews.id \
         WHERE reviews.kind = 'source'",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .ok()
}

fn propose_call(description: &str) -> (&'static str, Value) {
    ("propose_source_change", json!({"description": description}))
}

#[tokio::test]
async fn propose_waits_for_the_candidate_then_shows_the_card_and_records_the_answer() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _s) = start(
        dir.path(),
        vec![propose_call("add a comment"), propose_call("again")],
        false,
    )
    .await;
    commit_tail(dir.path(), "\n// added by the agent\n");
    // No card before the propose call returns, and one by the time it has: the call waited.
    assert!(source(&app.watch_inbox().borrow()).is_none());
    assert_eq!(stored(dir.path()), None);
    let t = step(&app).await;
    assert!(t.contains(": 1 changed file ("), "{t}");
    let c = card(&app).await;
    assert_eq!(stored(dir.path()), Some((false, Some("waiting".into()))));
    assert_eq!(c.says.as_deref(), Some("add a comment"));
    assert!(
        c.conversation_id.is_some() && c.call_id.is_some(),
        "the card shows under its call: {c:?}"
    );
    let lines = texts(&c);
    assert!(
        lines
            .iter()
            .any(|l| l.starts_with(&format!("{FILE}: edited from "))),
        "{lines:?}"
    );
    assert!(lines.iter().any(|l| l == "Files: 1"), "{lines:?}");
    assert!(lines.iter().any(|l| l == "Build: passed"), "{lines:?}");
    assert!(lines
        .iter()
        .any(|l| l.ends_with(": passed") && l != "Build: passed"));
    assert!(!lines.iter().any(|l| l.ends_with(": failed")), "{lines:?}");
    assert!(lines.iter().any(|l| l == "Applies when the agent is idle"));
    assert!(added(&rows(&app, &c).await, "+// added by the agent"));
    assert_eq!(c.diff_unreadable, 0);

    // Install is recorded: the card leaves, a second answer is refused.
    answer(&app, &c, true).await.unwrap();
    inbox_until(&app, "the card gone", |i| source(i).is_none()).await;
    let again = answer(&app, &c, true).await;
    assert!(matches!(again, Err(AppError::Invalid(_))), "{again:?}");
    // The answer installs it: the change becomes the active generation once the agent is idle.
    within("installed", async {
        while GenerationStore::peek_or_empty(dir.path())
            .active_generation()
            .is_none()
        {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    assert_eq!(
        GenerationStore::peek_or_empty(dir.path()).active_generation(),
        Some(1)
    );

    // A restart shows no stale card: the slot is memory only.
    within("shutdown", app.shutdown()).await.unwrap();
}

/// The card previews a long diff, and every row of it is read in chunks, made again when the spool is gone. It goes
/// with the card.
#[tokio::test]
async fn a_long_source_diff_is_read_whole_in_chunks() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _s) = start(dir.path(), vec![propose_call("long")], false).await;
    let tail: String = (0..5_000).map(|i| format!("\n// line {i}")).collect();
    commit_tail(dir.path(), &format!("{tail}\n"));
    step(&app).await;
    let c = card(&app).await;
    assert_eq!(c.preview.len(), 40);
    assert!(c.diff_rows > 5_000, "{}", c.diff_rows);

    let all = rows(&app, &c).await;
    assert_eq!(all[..40], c.preview[..]);
    assert!(added(&all, "+// line 4999"));
    let of = diff_of(&c.id);
    let files = app
        .diff_files(of.clone(), c.diff_digest.clone(), 0)
        .await
        .unwrap();
    assert_eq!(
        files.iter().map(|f| f.shown.as_str()).collect::<Vec<_>>(),
        [FILE]
    );
    let spool = dir.path().join("cache/diffs").join(&c.diff_digest);
    std::fs::remove_file(&spool).unwrap();
    assert_eq!(rows(&app, &c).await, all);

    let replaced = "This change was replaced. Go back to the card.";
    let e = app
        .diff_chunk(of.clone(), "0".repeat(64), 0)
        .await
        .unwrap_err();
    assert!(e.to_string().contains(replaced), "{e}");

    answer(&app, &c, false).await.unwrap();
    assert!(!spool.exists(), "the dismissed card's spool is left");
    let e = app.diff_summary(of).await.unwrap_err();
    assert!(e.to_string().contains(replaced), "{e}");
    within("shutdown", app.shutdown()).await.unwrap();
}

/// A proposal waiting for its answer is on the disk before it shows: the next process finds it and can answer it.
#[tokio::test]
async fn a_pending_card_survives_a_restart_and_is_answered() {
    let dir = tempfile::tempdir().unwrap();
    let (app, server) = start(dir.path(), vec![propose_call("add a comment")], false).await;
    commit_tail(dir.path(), "\n// kept\n");
    step(&app).await;
    let before = card(&app).await;
    assert!(
        before.created_ms.is_some_and(|t| t > 0),
        "the card says when it arrived"
    );
    within("shutdown", app.shutdown()).await.unwrap();
    drop(app);

    let app = App::new(AppConfig::new(
        repo_config(dir.path(), &server),
        RecordingPlatform::new(),
    ));
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    assert_eq!(card(&app).await, before);
    answer(&app, &before, true).await.unwrap();
    inbox_until(&app, "the card gone", |i| source(i).is_none()).await;
    within("shutdown", app.shutdown()).await.unwrap();
}

/// Proposes one change, shows its card, and ends the process's app.
async fn shown_then_shut_down(dir: &Path) -> (UiReview, ScriptedServer) {
    let (app, server) = start(dir, vec![propose_call("add a comment")], false).await;
    commit_tail(dir, "\n// kept\n");
    step(&app).await;
    let c = card(&app).await;
    within("shutdown", app.shutdown()).await.unwrap();
    (c, server)
}

/// Starts an app again on `dir`, as the next process does.
async fn restart_app(dir: &Path, server: &ScriptedServer) -> Arc<App> {
    let app = App::new(AppConfig::new(
        repo_config(dir, server),
        RecordingPlatform::new(),
    ));
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    app
}

/// Changes the stored proposal between two runs, as a process that stopped at another point leaves it.
fn edit_stored(dir: &Path, sql: &str) {
    let db = rusqlite::Connection::open(dir.join("policy/policy.db")).unwrap();
    assert_eq!(db.execute(sql, []).unwrap(), 1, "{sql}");
}

/// As a process that stopped while the candidate was built leaves it: no card and no ask.
fn cut_off_while_evaluating(dir: &Path) {
    edit_stored(
        dir,
        "UPDATE reviews SET preparing = 1, card_json = json_object('description', \
         json_extract(card_json, '$.description'), 'messages', json_extract(card_json, '$.messages'), \
         'outside_src', json_extract(card_json, '$.outside_src'))",
    );
    edit_stored(dir, "DELETE FROM asks WHERE kind = 'review'");
}

/// As a process that stopped after the user's Install leaves it.
fn approved(dir: &Path) {
    edit_stored(
        dir,
        "UPDATE asks SET state = 'answered' WHERE kind = 'review'",
    );
}

async fn installed(dir: &Path) {
    within("installed", async {
        while GenerationStore::peek_or_empty(dir)
            .active_generation()
            .is_none()
        {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
}

fn dropped_notice(i: &UiInbox) -> bool {
    source(i).is_none()
        && i.notices
            .iter()
            .any(|n| n.title == "A proposed code change was dropped")
}

/// A process that ends while the candidate is built leaves no card; the next one builds it and shows it.
#[tokio::test]
async fn a_proposal_cut_off_while_evaluating_gets_its_card_after_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let (before, server) = shown_then_shut_down(dir.path()).await;
    cut_off_while_evaluating(dir.path());
    let app = restart_app(dir.path(), &server).await;
    let again = card(&app).await;
    assert_eq!(
        (again.id, again.says, again.sections, again.diff_digest),
        (before.id, before.says, before.sections, before.diff_digest)
    );
    within("shutdown", app.shutdown()).await.unwrap();
}

/// A process that ends between the user's Install and the install: the next one builds the change and installs it.
#[tokio::test]
async fn an_approved_change_installs_after_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let (_, server) = shown_then_shut_down(dir.path()).await;
    approved(dir.path());
    let app = restart_app(dir.path(), &server).await;
    assert!(source(&app.watch_inbox().borrow()).is_none());
    installed(dir.path()).await;
    within("shutdown", app.shutdown()).await.unwrap();

    // Used up: nothing is left to install or to ask.
    let app = restart_app(dir.path(), &server).await;
    assert!(source(&app.watch_inbox().borrow()).is_none());
    assert_eq!(stored(dir.path()), None);
    within("shutdown", app.shutdown()).await.unwrap();
}

#[tokio::test]
async fn a_rejected_change_stays_gone_after_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let (app, server) = start(dir.path(), vec![propose_call("add a comment")], false).await;
    commit_tail(dir.path(), "\n// no\n");
    step(&app).await;
    let c = card(&app).await;
    answer(&app, &c, false).await.unwrap();
    within("shutdown", app.shutdown()).await.unwrap();
    let app = restart_app(dir.path(), &server).await;
    let inbox = app.watch_inbox().borrow().clone();
    assert!(
        source(&inbox).is_none() && inbox.notices.is_empty(),
        "{inbox:?}"
    );
    within("shutdown", app.shutdown()).await.unwrap();
}

/// The stored digest ties the proposal to the files the card showed, and the stored base to the source it was made
/// on. A row that matches neither is dropped, and the user told.
#[tokio::test]
async fn a_stored_proposal_that_no_longer_matches_is_dropped_with_a_notice() {
    for sql in [
        "UPDATE reviews SET digest = '00'",
        "UPDATE reviews SET base = '0000000000000000000000000000000000000000 -'",
        "UPDATE reviews SET card_json = 'not a card'",
    ] {
        let dir = tempfile::tempdir().unwrap();
        let (_, server) = shown_then_shut_down(dir.path()).await;
        edit_stored(dir.path(), sql);
        let app = restart_app(dir.path(), &server).await;
        inbox_until(&app, sql, dropped_notice).await;
        within("shutdown", app.shutdown()).await.unwrap();
    }
}

/// A sandbox that stands in for a phone's: one that never answers, or one that cannot start.
struct BrokenSandbox {
    hangs: bool,
}

#[async_trait::async_trait]
impl SandboxRuntime for BrokenSandbox {
    async fn run(&self, _job: SandboxJob) -> Result<Message, SandboxError> {
        if self.hangs {
            std::future::pending::<()>().await;
        }
        Err(SandboxError::Start("not ready".into()))
    }
}

async fn restart_with_broken_sandbox(dir: &Path, server: &ScriptedServer, hangs: bool) -> Arc<App> {
    let mut cfg = repo_config(dir, server);
    cfg.sandbox = Arc::new(BrokenSandbox { hangs });
    let app = App::new(AppConfig::new(cfg, RecordingPlatform::new()));
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    app
}

/// Closing the agent while it checks a recovered proposal ends the check and frees the data directory.
#[tokio::test]
async fn closing_during_the_check_of_a_recovered_proposal_keeps_it_and_frees_the_directory() {
    let dir = tempfile::tempdir().unwrap();
    let (_, server) = shown_then_shut_down(dir.path()).await;
    cut_off_while_evaluating(dir.path());
    let app = restart_with_broken_sandbox(dir.path(), &server, true).await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    within("shutdown", app.shutdown()).await.unwrap();
    let app = restart_app(dir.path(), &server).await;
    assert_eq!(card(&app).await.says.as_deref(), Some("add a comment"));
    within("shutdown", app.shutdown()).await.unwrap();
}

/// A sandbox that cannot start says nothing about the change: the approval is kept and installs later.
#[tokio::test]
async fn an_approval_survives_a_build_that_could_not_run() {
    let dir = tempfile::tempdir().unwrap();
    let (_, server) = shown_then_shut_down(dir.path()).await;
    approved(dir.path());
    let app = restart_with_broken_sandbox(dir.path(), &server, false).await;
    inbox_until(&app, "the delay notice", |i| {
        i.notices
            .iter()
            .any(|n| n.title == "A code change was not installed")
    })
    .await;
    assert_eq!(
        GenerationStore::peek_or_empty(dir.path()).active_generation(),
        None
    );
    within("shutdown", app.shutdown()).await.unwrap();
    let app = restart_app(dir.path(), &server).await;
    installed(dir.path()).await;
    within("shutdown", app.shutdown()).await.unwrap();
}

/// With no UI attached, PiDroid closes the agent that waits only on the user. A source card shown before that is
/// still in the Inbox when the app is opened again.
#[tokio::test]
async fn a_pending_card_survives_the_close_for_waiting_on_the_user() {
    let dir = tempfile::tempdir().unwrap();
    let write = ("write", json!({"path": "/files/notes.md", "content": "hi"}));
    let (app, _s) = start(
        dir.path(),
        vec![propose_call("add a comment"), write],
        false,
    )
    .await;
    commit_tail(dir.path(), "\n// kept\n");
    step(&app).await;
    let before = card(&app).await;
    within("submit", app.submit_text("write it", vec![]))
        .await
        .unwrap();
    within("closed", async {
        while !app.debug_suspended() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    // Attaching the UI reopens the agent, which publishes the Inbox again.
    app.set_ui_visible(true);
    within("reopened", async {
        while app.debug_suspended() || app.with_agent(async |_| ()).await.is_err() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(source(&app.watch_inbox().borrow()), Some(&before));
    within("shutdown", app.shutdown()).await.unwrap();
}

/// The card names the proposed commit (12 hex) and carries its messages.
#[tokio::test]
async fn card_carries_commit_and_messages() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _s) = start(dir.path(), vec![propose_call("tail")], false).await;
    let head = commit_append(dir.path(), FILE, "\n// tail\n");
    step(&app).await;
    let lines = texts(&card(&app).await);
    assert!(
        lines.contains(&format!("Commit {}", &head[..12])),
        "{lines:?}"
    );
    assert!(
        lines.contains(&format!("\u{2022} Append to {FILE}")),
        "{lines:?}"
    );
    assert!(!lines.iter().any(|l| l.contains("other file")), "{lines:?}");
    within("shutdown", app.shutdown()).await.unwrap();
}

#[tokio::test]
async fn a_second_proposal_replaces_the_card_and_the_old_answer_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _s) = start(
        dir.path(),
        vec![propose_call("first"), propose_call("second")],
        false,
    )
    .await;
    commit_tail(dir.path(), "\n// one\n");
    step(&app).await;
    let first = card(&app).await;
    assert!(!first.replaced);
    commit_tail(dir.path(), "\n// two\n");
    step(&app).await;
    let second = inbox_until(&app, "the second card", |i| {
        source(i).is_some_and(|c| c.says.as_deref() == Some("second"))
    })
    .await;
    let second = source(&second).unwrap().clone();
    assert_ne!(first.id, second.id);
    assert!(second.replaced);
    let stale = answer(&app, &first, true).await;
    assert!(
        matches!(&stale, Err(AppError::Invalid(t)) if t == "That proposal was already answered or replaced."),
        "{stale:?}"
    );
    // The refused answer left the current card alone; dismissing it clears the Inbox.
    assert!(source(&app.watch_inbox().borrow()).is_some());
    answer(&app, &second, false).await.unwrap();
    inbox_until(&app, "the card gone", |i| source(i).is_none()).await;
    within("shutdown", app.shutdown()).await.unwrap();
}

/// A card built again since the user saw it is not the one they answered.
#[tokio::test]
async fn answer_with_an_outdated_card_digest_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _s) = start(dir.path(), vec![propose_call("add")], false).await;
    commit_tail(dir.path(), "\n// one\n");
    step(&app).await;
    let mut c = card(&app).await;
    c.card_digest = "00".into();
    let e = answer(&app, &c, true).await;
    assert!(
        matches!(&e, Err(AppError::Invalid(t)) if t.contains("changed since you saw it")),
        "{e:?}"
    );
    assert_eq!(stored(dir.path()), Some((false, Some("waiting".into()))));
    assert!(source(&app.watch_inbox().borrow()).is_some());
    within("shutdown", app.shutdown()).await.unwrap();
}

#[tokio::test]
async fn dismiss_tells_the_conversation() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _s) = start(dir.path(), vec![propose_call("add")], false).await;
    commit_tail(dir.path(), "\n// one\n");
    step(&app).await;
    let c = card(&app).await;
    answer(&app, &c, false).await.unwrap();
    within("told", async {
        while app
            .watch_conversation()
            .borrow()
            .items
            .iter()
            .filter(|i| {
                i.kind == UiItemKind::Note
                    && i.text == "You dismissed the change to PiDroid's code."
            })
            .count()
            != 1
        {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    within("shutdown", app.shutdown()).await.unwrap();
}

/// Going to other code in Settings leaves no card with a diff against code that does not run.
#[tokio::test]
async fn a_switch_of_code_withdraws_a_waiting_card() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _s) = start(dir.path(), vec![propose_call("add")], false).await;
    commit_tail(dir.path(), "\n// one\n");
    step(&app).await;
    card(&app).await;
    install_another(dir.path());
    within("switch", app.set_js_generation(None)).await.unwrap();
    // Back on the base the card is still right.
    assert!(source(&app.watch_inbox().borrow()).is_some());
    within("switch", app.set_js_generation(Some(1)))
        .await
        .unwrap();
    inbox_until(&app, "the card withdrawn", dropped_notice).await;
    assert_eq!(stored(dir.path()), None);
    within("shutdown", app.shutdown()).await.unwrap();
}

#[tokio::test]
async fn a_change_that_does_not_build_gets_no_card() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _s) = start(dir.path(), vec![propose_call("broken")], true).await;
    commit_tail(dir.path(), "\nexport const = ;\n");
    let t = step(&app).await;
    assert!(
        t.contains("did not pass") && t.contains("propose again"),
        "the agent gets the failure: {t}"
    );
    assert!(source(&app.watch_inbox().borrow()).is_none());
    assert_eq!(stored(dir.path()), None);
    within("shutdown", app.shutdown()).await.unwrap();
}

/// Installs an empty change over the base, as another way of changing the code would.
fn install_another(dir: &Path) {
    let m: BaseManifest =
        serde_json::from_slice(&std::fs::read(dir.join("js/base/manifest.json")).unwrap()).unwrap();
    GenerationStore::open(dir)
        .unwrap()
        .install(
            &Overlay::default(),
            GenMeta {
                base_commit: m.repo_commit.clone(),
                commit: m.repo_commit,
                interface: m.interface_version,
                created_ms: 1,
                smoke: SmokeResults { results: vec![] },
                snapshot_digest: "x".into(),
                description: "x".into(),
                changes: Vec::new(),
            },
        )
        .unwrap();
}

#[tokio::test]
async fn install_is_refused_when_the_installed_source_moved_on() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _s) = start(dir.path(), vec![propose_call("late")], false).await;
    commit_tail(dir.path(), "\n// late\n");
    step(&app).await;
    let c = card(&app).await;
    // Another change is installed after the card was made.
    install_another(dir.path());
    let e = answer(&app, &c, true).await.unwrap_err();
    let AppError::Invalid(text) = e else {
        panic!("{e:?}")
    };
    assert!(
        text.contains("source changed") && text.contains("propose it again"),
        "{text}"
    );
    inbox_until(&app, "the card dropped", |i| source(i).is_none()).await;
    within("shutdown", app.shutdown()).await.unwrap();
}

/// A proposal an earlier release stored cannot be taken back: it is withdrawn, with a notice unless its change is
/// installed, and never installs.
#[tokio::test]
async fn an_earlier_releases_proposal_is_withdrawn() {
    for (ask, installed_already) in [(None, false), (Some("answered"), false), (None, true)] {
        let dir = tempfile::tempdir().unwrap();
        let (_, server) = shown_then_shut_down(dir.path()).await;
        if installed_already {
            install_another(dir.path());
        }
        let digest = if installed_already { "x" } else { "ff" };
        edit_stored(
            dir.path(),
            &format!("UPDATE reviews SET base = '2.5.0', card_json = NULL, digest = '{digest}'"),
        );
        match ask {
            Some(_) => approved(dir.path()),
            None => edit_stored(dir.path(), "DELETE FROM asks WHERE kind = 'review'"),
        }
        let app = restart_app(dir.path(), &server).await;
        if installed_already {
            tokio::time::sleep(Duration::from_secs(1)).await;
            let inbox = app.watch_inbox().borrow().clone();
            assert!(
                source(&inbox).is_none() && inbox.notices.is_empty(),
                "{inbox:?}"
            );
        } else {
            inbox_until(&app, "withdrawn", |i| {
                source(i).is_none()
                    && i.notices.iter().any(|n| {
                        n.title == "A code change waiting for your review was withdrawn"
                            && n.body.starts_with("PiDroid was updated")
                    })
            })
            .await;
            assert_eq!(
                GenerationStore::peek_or_empty(dir.path()).active_generation(),
                None
            );
        }
        assert_eq!(stored(dir.path()), None);
        within("shutdown", app.shutdown()).await.unwrap();
    }
}

#[tokio::test]
async fn the_card_follows_a_file_the_app_died_comparing() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _s) = start(dir.path(), vec![propose_call("a big file")], false).await;
    // Big enough to be guarded.
    let big = "\n".repeat(290_000);
    let work = common::working_copy(dir.path());
    std::fs::write(work.join("runtime-js/src/big.ts"), &big).unwrap();
    common::git(&work, &["add", "runtime-js/src/big.ts"]);
    common::git(&work, &["commit", "-q", "-m", "A big file"]);
    let mark = async || {
        app.with_agent(async |a| a.extensions().debug_mark_diff("src/big.ts", big.as_bytes()))
            .await
            .unwrap()
    };
    mark().await;
    step(&app).await;
    let c = card(&app).await;
    assert_eq!(c.diff_unreadable, 1);

    app.retry_diff(diff_of(&c.id), c.diff_digest.clone())
        .await
        .unwrap();
    inbox_until(&app, "the card to follow", |i| {
        source(i).is_some_and(|r| r.diff_unreadable == 0)
    })
    .await;
    let e = answer(&app, &c, true).await.unwrap_err();
    assert!(e.to_string().contains("changed since you saw it"), "{e}");

    // It dies while the diff is made again for the screen: the card says so too.
    mark().await;
    std::fs::remove_dir_all(dir.path().join("cache/diffs")).unwrap();
    app.diff_summary(diff_of(&c.id)).await.unwrap();
    inbox_until(&app, "the card to follow again", |i| {
        source(i).is_some_and(|r| r.diff_unreadable == 1)
    })
    .await;
}
