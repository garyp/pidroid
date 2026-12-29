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
use pidroid_core::ui::api::types::{UiInbox, UiSourceProposal};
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

async fn card(app: &App) -> UiSourceProposal {
    inbox_until(app, "a source card", |i| i.source.is_some())
        .await
        .source
        .clone()
        .unwrap()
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
    assert!(app.watch_inbox().borrow().source.is_none());
    let t = step(&app).await;
    assert!(t.contains(": 1 changed file ("), "{t}");
    let c = card(&app).await;
    assert_eq!(c.description, "add a comment");
    assert_eq!(c.files.len(), 1);
    assert_eq!(
        (c.files[0].path.as_str(), c.files[0].status.as_str()),
        (FILE, "edited")
    );
    assert_eq!(c.files[0].base_hash12.len(), 12);
    assert!(c
        .diff
        .iter()
        .any(|l| l.kind == "added" && l.text == "+// added by the agent"));
    assert_eq!(c.truncated, 0);
    assert!(c.build_ok && c.applies_when_idle);
    assert!(
        !c.smoke.is_empty() && c.smoke.iter().all(|s| s.ok),
        "{:?}",
        c.smoke
    );
    let manifest: BaseManifest =
        serde_json::from_slice(&std::fs::read(dir.path().join("js/base/manifest.json")).unwrap())
            .unwrap();
    assert!(manifest.repo_commit.starts_with(&c.from_commit));

    // Install is recorded: the card leaves, a second answer is refused.
    within("install", app.answer_source_proposal(c.id.clone(), true))
        .await
        .unwrap();
    inbox_until(&app, "the card gone", |i| i.source.is_none()).await;
    let again = app.answer_source_proposal(c.id.clone(), true).await;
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
    within(
        "install",
        app.answer_source_proposal(before.id.clone(), true),
    )
    .await
    .unwrap();
    inbox_until(&app, "the card gone", |i| i.source.is_none()).await;
    within("shutdown", app.shutdown()).await.unwrap();
}

/// Proposes one change, shows its card, and ends the process's app.
async fn shown_then_shut_down(dir: &Path) -> (UiSourceProposal, ScriptedServer) {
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
    i.source.is_none()
        && i.notices
            .iter()
            .any(|n| n.title == "A proposed code change was dropped")
}

/// A process that ends while the candidate is built leaves no card; the next one builds it and shows it.
#[tokio::test]
async fn a_proposal_cut_off_while_evaluating_gets_its_card_after_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let (before, server) = shown_then_shut_down(dir.path()).await;
    edit_stored(
        dir.path(),
        "UPDATE source_proposals SET state = 'evaluating', card_id = NULL, card_json = NULL",
    );
    let app = restart_app(dir.path(), &server).await;
    let again = card(&app).await;
    assert_eq!(
        (again.commit, again.description, again.files),
        (before.commit, before.description, before.files)
    );
    within("shutdown", app.shutdown()).await.unwrap();
}

/// A process that ends between the user's Install and the install: the next one builds the change and installs it.
#[tokio::test]
async fn an_approved_change_installs_after_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let (_, server) = shown_then_shut_down(dir.path()).await;
    edit_stored(dir.path(), "UPDATE source_proposals SET state = 'approved'");
    let app = restart_app(dir.path(), &server).await;
    assert!(app.watch_inbox().borrow().source.is_none());
    installed(dir.path()).await;
    within("shutdown", app.shutdown()).await.unwrap();

    // Used up: nothing is left to install or to ask.
    let app = restart_app(dir.path(), &server).await;
    assert!(app.watch_inbox().borrow().source.is_none());
    within("shutdown", app.shutdown()).await.unwrap();
}

#[tokio::test]
async fn a_rejected_change_stays_gone_after_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let (app, server) = start(dir.path(), vec![propose_call("add a comment")], false).await;
    commit_tail(dir.path(), "\n// no\n");
    step(&app).await;
    let c = card(&app).await;
    within("reject", app.answer_source_proposal(c.id, false))
        .await
        .unwrap();
    within("shutdown", app.shutdown()).await.unwrap();
    let app = restart_app(dir.path(), &server).await;
    let inbox = app.watch_inbox().borrow().clone();
    assert!(
        inbox.source.is_none() && inbox.notices.is_empty(),
        "{inbox:?}"
    );
    within("shutdown", app.shutdown()).await.unwrap();
}

/// The stored digest ties the proposal to the files the card showed, and the stored base to the source it was made
/// on. A row that matches neither is dropped, and the user told.
#[tokio::test]
async fn a_stored_proposal_that_no_longer_matches_is_dropped_with_a_notice() {
    for sql in [
        "UPDATE source_proposals SET digest = '00'",
        "UPDATE source_proposals SET base_commit = '0000000000000000000000000000000000000000'",
        "UPDATE source_proposals SET card_json = 'not a card'",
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
    edit_stored(
        dir.path(),
        "UPDATE source_proposals SET state = 'evaluating', card_id = NULL, card_json = NULL",
    );
    let app = restart_with_broken_sandbox(dir.path(), &server, true).await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    within("shutdown", app.shutdown()).await.unwrap();
    let app = restart_app(dir.path(), &server).await;
    assert_eq!(card(&app).await.description, "add a comment");
    within("shutdown", app.shutdown()).await.unwrap();
}

/// A sandbox that cannot start says nothing about the change: the approval is kept and installs later.
#[tokio::test]
async fn an_approval_survives_a_build_that_could_not_run() {
    let dir = tempfile::tempdir().unwrap();
    let (_, server) = shown_then_shut_down(dir.path()).await;
    edit_stored(dir.path(), "UPDATE source_proposals SET state = 'approved'");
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
    assert_eq!(app.watch_inbox().borrow().source, Some(before));
    within("shutdown", app.shutdown()).await.unwrap();
}

/// The card names the proposed commit (12 hex) and carries its messages; `outside_src` is carried too.
#[tokio::test]
async fn card_carries_commit_and_messages() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _s) = start(dir.path(), vec![propose_call("tail")], false).await;
    let head = commit_append(dir.path(), FILE, "\n// tail\n");
    step(&app).await;
    let c = card(&app).await;
    assert_eq!(c.commit, head[..12]);
    assert_eq!(c.commit.len(), 12);
    assert_eq!(c.messages, vec![format!("Append to {FILE}")]);
    assert_eq!(c.outside_src, 0);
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
    commit_tail(dir.path(), "\n// two\n");
    step(&app).await;
    let second = inbox_until(&app, "the second card", |i| {
        i.source.as_ref().is_some_and(|c| c.description == "second")
    })
    .await
    .source
    .clone()
    .unwrap();
    assert_ne!(first.id, second.id);
    let stale = app.answer_source_proposal(first.id.clone(), true).await;
    assert!(matches!(stale, Err(AppError::Invalid(_))), "{stale:?}");
    // The refused answer left the current card alone; rejecting it clears the Inbox.
    assert!(app.watch_inbox().borrow().source.is_some());
    within("reject", app.answer_source_proposal(second.id, false))
        .await
        .unwrap();
    inbox_until(&app, "the card gone", |i| i.source.is_none()).await;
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
    assert!(app.watch_inbox().borrow().source.is_none());
    within("shutdown", app.shutdown()).await.unwrap();
}

#[tokio::test]
async fn install_is_refused_when_the_installed_source_moved_on() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _s) = start(dir.path(), vec![propose_call("late")], false).await;
    commit_tail(dir.path(), "\n// late\n");
    step(&app).await;
    let c = card(&app).await;
    // Another change is installed after the card was made.
    let m: BaseManifest =
        serde_json::from_slice(&std::fs::read(dir.path().join("js/base/manifest.json")).unwrap())
            .unwrap();
    GenerationStore::open(dir.path())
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
    let e = app
        .answer_source_proposal(c.id.clone(), true)
        .await
        .unwrap_err();
    let AppError::Invalid(text) = e else {
        panic!("{e:?}")
    };
    assert!(
        text.contains("source changed") && text.contains("propose it again"),
        "{text}"
    );
    inbox_until(&app, "the card dropped", |i| i.source.is_none()).await;
    within("shutdown", app.shutdown()).await.unwrap();
}
