//! Approvals in the runtime: the `beforeTool` gate, its Durable signal, and parking and
//! resuming a turn that waits on approval (Phase 1a Task 13a, spec §7.3).

use crate::common;

use common::{script, tool_results, within, Answers};

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use common::test_config;
use pidroid_core::agent::{Agent, AgentConfig, SubmitOutcome};
use pidroid_core::app::{App, AppConfig, AppStatus};
use pidroid_core::broker::capability::{Defaults, Mode};
use pidroid_core::broker::path::Verb;
use pidroid_core::broker::{
    ApprovalAnswer, ApprovalChannel, Broker, BrokerError, GrantScope, GrantSpec, PendingApproval,
    Request, SystemClock,
};
use pidroid_core::datadir::{DataDir, DataDirError};
use pidroid_core::policy::PolicyStore;
use pidroid_core::runtime::Message;
use pidroid_core::waker::{RecordingPlatform, WakePlan};
use serde_json::{json, Value};
use test_support::{ScriptedServer, Step};

const HELLO: &str = include_str!("fixtures/anthropic_hello.sse");
const TOOL_WRITE: &str = include_str!("fixtures/anthropic_tool_write.sse");
const TOOL_WRITE_REL: &str = include_str!("fixtures/anthropic_tool_write_rel.sse");
const TOOL_WRITE_TWO: &str = include_str!("fixtures/anthropic_tool_write_two.sse");

/// Request 0 gets `first`, every later request the hello fixture.
async fn server(first: &str) -> ScriptedServer {
    ScriptedServer::start(vec![("/v1/messages", vec![script(first), script(HELLO)])]).await
}

async fn start(dir: &Path, server: &ScriptedServer) -> Agent {
    within("start", Agent::start(test_config(dir, &server.origin())))
        .await
        .unwrap()
}

/// Starts again once the previous agent's lock is released.
async fn restart(dir: &Path, cfg: impl Fn() -> AgentConfig) -> Agent {
    within("start again", async {
        loop {
            match Agent::start(cfg()).await {
                Err(pidroid_core::agent::AgentError::DataDirLocked) => {
                    tokio::time::sleep(Duration::from_millis(20)).await
                }
                res => return res.unwrap_or_else(|e| panic!("start {}: {e}", dir.display())),
            }
        }
    })
    .await
}

fn notes(dir: &Path) -> PathBuf {
    dir.join("vfs/files/notes.md")
}

/// The one pending approval, checked to be the card for writing `/files/notes.md`.
fn the_card(pending: &[PendingApproval]) -> PendingApproval {
    card_for(pending, "notes.md")
}

/// The one pending approval, checked to be the card for writing `/files/<name>`.
fn card_for(pending: &[PendingApproval], name: &str) -> PendingApproval {
    assert_eq!(pending.len(), 1, "{pending:?}");
    let p = pending[0].clone();
    assert_eq!(p.request.verb(), Verb::Write);
    assert_eq!(p.request.path().as_str(), format!("/fs/files/{name}"));
    assert_eq!(p.request.to_string(), format!("write /fs/files/{name}"));
    assert!(p.request.args().is_empty());
    assert_eq!(
        p.description,
        format!("Change or delete files at /files/{name}")
    );
    assert_eq!(p.tool, "write");
    assert!(p.once_allowed);
    p
}

fn assistant_last(transcript: &[(String, String)]) -> &str {
    let (role, text) = transcript.last().expect("a transcript");
    assert_eq!(role, "assistant");
    text
}

/// A broker over the data directory's `policy.db`, as an offline CLI opens it.
pub(crate) fn offline_broker(dir: &Path) -> Arc<Broker> {
    let store = PolicyStore::open(&dir.join("policy/policy.db")).unwrap();
    let defaults = Defaults {
        model_providers: std::sync::RwLock::new(Arc::new(vec!["anthropic".into()])),
        ..Defaults::default()
    };
    Broker::new(store, defaults, Arc::new(SystemClock))
}

#[tokio::test]
async fn ask_parks_then_allow_once_runs() {
    let server = server(TOOL_WRITE).await;
    let dir = tempfile::tempdir().unwrap();
    let agent = start(dir.path(), &server).await;

    let outcome = within("submit", agent.submit("write it", "r1", None))
        .await
        .unwrap();
    assert_eq!(outcome, SubmitOutcome::Parked);
    let card = the_card(&agent.approvals().pending().unwrap());
    assert!(!notes(dir.path()).exists());

    agent
        .approvals()
        .answer(&card.id, ApprovalAnswer::Allow(GrantScope::Once))
        .await
        .unwrap();
    let wake = within("resume", agent.resume()).await.unwrap();
    assert!(!wake.active, "{wake:?}");
    assert_eq!(std::fs::read_to_string(notes(dir.path())).unwrap(), "hi");
    let transcript = agent.transcript().await.unwrap();
    assert_eq!(assistant_last(&transcript), "Hello there.");
    assert!(agent.approvals().pending().unwrap().is_empty());

    // The lease belongs to the tool call: a host call that names none is refused.
    let out = agent
        .debug_host_call(
            "vfs_write",
            Message {
                json: json!({"path": "/files/notes.md", "data": {"$buf": 0}, "append": false})
                    .to_string(),
                bufs: vec![b"x".to_vec()],
            },
        )
        .await
        .unwrap();
    let v: Value = serde_json::from_str(&out.json).unwrap();
    let msg = v["error"]["message"].as_str().unwrap_or_default();
    assert!(msg.starts_with("CapabilityRequired"), "{v}");
    assert_eq!(std::fs::read_to_string(notes(dir.path())).unwrap(), "hi");
}

/// The bundle took the raw host functions off `globalThis` as it loaded (and start checked
/// it), so a module loaded after boot, as an extension is, cannot reach them.
#[tokio::test]
async fn raw_host_is_gone_after_boot() {
    let server = server(HELLO).await;
    let dir = tempfile::tempdir().unwrap();
    let agent = start(dir.path(), &server).await;
    let out = agent
        .debug_eval(
            r#"return [typeof globalThis.__host, "__host" in globalThis,
                       typeof globalThis.__pidroidSetCallLookup];"#,
        )
        .await
        .unwrap();
    assert_eq!(out, r#"["undefined",false,"undefined"]"#);
    within("close", agent.close()).await.unwrap();
}

/// Two `write` calls in one round park on two cards. Allowing one runs that call only: the
/// other call's host calls never ride its lease (ruling O9).
#[tokio::test]
async fn parallel_calls_do_not_share_a_lease() {
    let server = server(TOOL_WRITE_TWO).await;
    let dir = tempfile::tempdir().unwrap();
    let agent = start(dir.path(), &server).await;

    let outcome = within("submit", agent.submit("write both", "r1", None))
        .await
        .unwrap();
    assert_eq!(outcome, SubmitOutcome::Parked);
    within("resume", agent.resume()).await.unwrap();
    let pending = agent.approvals().pending().unwrap();
    let card = |path: &str| {
        pending
            .iter()
            .find(|p| p.description == format!("Change or delete files at {path}"))
            .unwrap_or_else(|| panic!("no card for {path}: {pending:?}"))
            .clone()
    };
    let (a, b) = (card("/files/a.md"), card("/files/b.md"));
    assert_eq!(pending.len(), 2, "{pending:?}");
    assert_ne!(a.task_id, b.task_id);

    agent
        .approvals()
        .answer(&a.id, ApprovalAnswer::Allow(GrantScope::Once))
        .await
        .unwrap();
    within("resume", agent.resume()).await.unwrap();
    let files = dir.path().join("vfs/files");
    assert_eq!(std::fs::read_to_string(files.join("a.md")).unwrap(), "a");
    assert!(!files.join("b.md").exists());
    assert_eq!(agent.approvals().pending().unwrap(), vec![b]);
}

#[tokio::test]
async fn deny_blocks() {
    let server = server(TOOL_WRITE).await;
    let dir = tempfile::tempdir().unwrap();
    let agent = start(dir.path(), &server).await;

    let outcome = within("submit", agent.submit("write it", "r1", None))
        .await
        .unwrap();
    assert_eq!(outcome, SubmitOutcome::Parked);
    let card = the_card(&agent.approvals().pending().unwrap());
    agent
        .approvals()
        .answer(&card.id, ApprovalAnswer::Deny(GrantScope::Once))
        .await
        .unwrap();
    let wake = within("resume", agent.resume()).await.unwrap();
    assert!(!wake.active, "{wake:?}");

    assert!(!notes(dir.path()).exists());
    let results = tool_results(&agent).await;
    assert!(
        results
            .iter()
            .any(|t| t.contains("Denied by the user: write /fs/files/notes.md")),
        "{results:?}"
    );
    assert!(agent.approvals().pending().unwrap().is_empty());
    let transcript = agent.transcript().await.unwrap();
    assert_eq!(assistant_last(&transcript), "Hello there.");
}

/// R4: input submitted while another turn is parked queues behind it, and `submit` reports
/// `Parked` instead of waiting for a park that already happened.
#[tokio::test]
async fn submit_while_parked_returns_parked() {
    let server = ScriptedServer::start(vec![(
        "/v1/messages",
        vec![script(TOOL_WRITE), script(HELLO), script(HELLO)],
    )])
    .await;
    let dir = tempfile::tempdir().unwrap();
    let agent = start(dir.path(), &server).await;

    let outcome = within("submit r1", agent.submit("write it", "r1", None))
        .await
        .unwrap();
    assert_eq!(outcome, SubmitOutcome::Parked);
    let outcome = tokio::time::timeout(Duration::from_secs(5), agent.submit("again", "r2", None))
        .await
        .expect("submit r2 behind a parked turn did not return within 5 s")
        .unwrap();
    assert_eq!(outcome, SubmitOutcome::Parked);

    let card = the_card(&agent.approvals().pending().unwrap());
    agent
        .approvals()
        .answer(&card.id, ApprovalAnswer::Allow(GrantScope::Once))
        .await
        .unwrap();
    let wake = within("resume", agent.resume()).await.unwrap();
    assert!(!wake.active, "{wake:?}");
    assert_eq!(std::fs::read_to_string(notes(dir.path())).unwrap(), "hi");
    let transcript = agent.transcript().await.unwrap();
    let users: Vec<&str> = transcript
        .iter()
        .filter(|(role, _)| role == "user")
        .map(|(_, text)| text.as_str())
        .collect();
    assert_eq!(users, ["write it", "again"], "{transcript:?}");
    assert_eq!(assistant_last(&transcript), "Hello there.");
}

/// R4: a call a deny grant refuses is blocked with text naming the permission setting, not
/// the user, and asks nothing.
#[tokio::test]
async fn deny_grant_blocks_as_permission_setting() {
    let server = server(TOOL_WRITE).await;
    let dir = tempfile::tempdir().unwrap();
    let agent = start(dir.path(), &server).await;
    agent
        .grants()
        .set(GrantSpec {
            verb: pidroid_core::broker::path::Verb::Write,
            path: pidroid_core::broker::path::parse("/fs/files").unwrap(),
            matching: pidroid_core::broker::path::Match::Prefix,
            mode: Mode::Deny,
            scope: GrantScope::Always,
            conversation: None,
            label: None,
        })
        .unwrap();

    let outcome = within("submit", agent.submit("write it", "r1", None))
        .await
        .unwrap();
    assert_eq!(outcome, SubmitOutcome::Answered);
    assert!(agent.approvals().pending().unwrap().is_empty());
    assert!(!notes(dir.path()).exists());
    let results = tool_results(&agent).await;
    assert!(
        results.iter().any(|t| t.contains(
            "CapabilityDenied: Blocked by a permission setting: write /fs/files/notes.md"
        )),
        "{results:?}"
    );
}

/// An approval 2.5.0 left waiting is asked about again after the update, and an answer it recorded and did not deliver
/// reaches its call.
#[tokio::test]
async fn a_2_5_0_approval_goes_on_after_the_update() {
    for answered_before in [false, true] {
        let server = server(TOOL_WRITE).await;
        let dir = tempfile::tempdir().unwrap();
        let origin = server.origin();
        let cfg = || test_config(dir.path(), &origin);
        let agent = start(dir.path(), &server).await;
        within("submit", agent.submit("write it", "r1", None))
            .await
            .unwrap();
        within("close", agent.close()).await.unwrap();
        let allow = async |channel: &ApprovalChannel| {
            let card = the_card(&channel.pending().unwrap());
            channel
                .answer(&card.id, ApprovalAnswer::Allow(GrantScope::Once))
                .await
                .unwrap();
        };
        if answered_before {
            allow(&ApprovalChannel::offline(offline_broker(dir.path()))).await;
        }
        common::as_2_5_0(&dir.path().join("policy/policy.db"));

        let agent = restart(dir.path(), cfg).await;
        if !answered_before {
            allow(&agent.approvals()).await;
        }
        within("resume", agent.resume()).await.unwrap();
        assert_eq!(std::fs::read_to_string(notes(dir.path())).unwrap(), "hi");
        assert_eq!(server.requests().len(), 2);
        within("close", agent.close()).await.unwrap();
    }
}

/// Review Focus 1: an answer recorded while no agent runs reaches the parked task at the next
/// boot, exactly once.
#[tokio::test]
async fn answer_while_stopped_delivered_on_boot() {
    let server = server(TOOL_WRITE).await;
    let dir = tempfile::tempdir().unwrap();
    let origin = server.origin();
    let cfg = || test_config(dir.path(), &origin);
    let agent = start(dir.path(), &server).await;
    let outcome = within("submit", agent.submit("write it", "r1", None))
        .await
        .unwrap();
    assert_eq!(outcome, SubmitOutcome::Parked);
    within("close", agent.close()).await.unwrap();

    {
        let channel = ApprovalChannel::offline(offline_broker(dir.path()));
        let card = the_card(&channel.pending().unwrap());
        channel
            .answer(&card.id, ApprovalAnswer::Allow(GrantScope::Once))
            .await
            .unwrap();
    }

    let agent = restart(dir.path(), cfg).await;
    let wake = within("resume", agent.resume()).await.unwrap();
    assert!(!wake.active, "{wake:?}");
    assert_eq!(std::fs::read_to_string(notes(dir.path())).unwrap(), "hi");
    assert_eq!(server.requests().len(), 2);
    assert!(offline_broker(dir.path()).undelivered().unwrap().is_empty());
    let mtime = std::fs::metadata(notes(dir.path()))
        .unwrap()
        .modified()
        .unwrap();

    within("poison", agent.debug_poison_runtime())
        .await
        .unwrap();
    let wake = within("resume 2", agent.resume()).await.unwrap();
    assert!(!wake.active, "{wake:?}");
    let mtime2 = std::fs::metadata(notes(dir.path()))
        .unwrap()
        .modified()
        .unwrap();
    assert_eq!(mtime, mtime2, "nothing written again");
    assert_eq!(server.requests().len(), 2);
}

/// A channel kept after its agent is dropped holds the runtime only weakly: the runtime and
/// its storage go with the agent, an answer is recorded but not delivered (the next boot
/// delivers it), and dropping the channel then releases the data directory.
#[tokio::test]
async fn channel_outliving_agent_releases_runtime() {
    let server = server(TOOL_WRITE).await;
    let dir = tempfile::tempdir().unwrap();
    let origin = server.origin();
    let agent = start(dir.path(), &server).await;
    let outcome = within("submit", agent.submit("write it", "r1", None))
        .await
        .unwrap();
    assert_eq!(outcome, SubmitOutcome::Parked);
    let channel = agent.approvals();
    let sqlite = Arc::downgrade(&agent.debug_sqlite().await.unwrap());
    drop(agent);
    within("runtime and storage released", async {
        while sqlite.strong_count() > 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;

    let card = the_card(&channel.pending().unwrap());
    within(
        "answer",
        channel.answer(&card.id, ApprovalAnswer::Allow(GrantScope::Once)),
    )
    .await
    .unwrap();
    assert_eq!(offline_broker(dir.path()).undelivered().unwrap().len(), 1);
    // The channel's broker still holds the lock; dropping it releases the directory.
    assert!(matches!(
        DataDir::open(dir.path().to_path_buf()),
        Err(DataDirError::Locked)
    ));
    drop(channel);
    // The lock's remaining holders, the egress I/O thread and the runtime actor's host
    // table, are dropped when their threads exit, a moment after the SQLite host is released.
    let unlocked = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            match DataDir::open(dir.path().to_path_buf()) {
                Err(DataDirError::Locked) => tokio::time::sleep(Duration::from_millis(10)).await,
                res => return drop(res.unwrap()),
            }
        }
    })
    .await;
    assert!(
        unlocked.is_ok(),
        "still locked 5 s after the channel is gone"
    );

    let agent = restart(dir.path(), || test_config(dir.path(), &origin)).await;
    let wake = within("resume", agent.resume()).await.unwrap();
    assert!(!wake.active, "{wake:?}");
    assert_eq!(std::fs::read_to_string(notes(dir.path())).unwrap(), "hi");
    within("close", agent.close()).await.unwrap();
}

/// A 529 retry sleeps with a deadline under the 2-minute grace window: not a park, and the
/// adapter's own timer runs the retry.
#[tokio::test]
async fn retry_backoff_still_runs() {
    let server = ScriptedServer::start(vec![(
        "/v1/messages",
        vec![
            vec![
                Step::Status(529),
                Step::Header("content-type", "application/json".into()),
                Step::Chunk(
                    br#"{"type":"error","error":{"type":"overloaded_error","message":"Overloaded"}}"#
                        .to_vec(),
                ),
                Step::End,
            ],
            script(HELLO),
        ],
    )])
    .await;
    let dir = tempfile::tempdir().unwrap();
    let agent = start(dir.path(), &server).await;
    let outcome = within("submit", agent.submit("hello", "r1", None))
        .await
        .unwrap();
    assert_eq!(outcome, SubmitOutcome::Answered);
    assert_eq!(server.requests().len(), 2);
    let transcript = agent.transcript().await.unwrap();
    assert_eq!(assistant_last(&transcript), "Hello there.");
}

/// R4: resubmitting a request that already settled, on an idle Harness, reports its outcome:
/// idle is not parked.
#[tokio::test]
async fn resubmit_settled_request_is_answered() {
    let server = server(HELLO).await;
    let dir = tempfile::tempdir().unwrap();
    let agent = start(dir.path(), &server).await;
    let outcome = within("submit", agent.submit("hello", "r1", None))
        .await
        .unwrap();
    assert_eq!(outcome, SubmitOutcome::Answered);
    let outcome = within("submit again", agent.submit("hello", "r1", None))
        .await
        .unwrap();
    assert_eq!(outcome, SubmitOutcome::Answered);
    assert_eq!(server.requests().len(), 1);
}

#[tokio::test]
async fn resume_when_already_idle() {
    let server = server(HELLO).await;
    let dir = tempfile::tempdir().unwrap();
    let agent = start(dir.path(), &server).await;
    let t0 = Instant::now();
    let wake = tokio::time::timeout(Duration::from_secs(1), agent.resume())
        .await
        .expect("resume on an idle harness returns within 1 s")
        .unwrap();
    assert!(!wake.active, "{wake:?}");
    eprintln!("idle resume took {:?}", t0.elapsed());
}

/// The model names `@notes.md` with cwd `/files`: the card and the host call name the same
/// path, so the once grant the answer mints is the one the write spends.
#[tokio::test]
async fn declared_path_matches_host_call() {
    let server = server(TOOL_WRITE_REL).await;
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = test_config(dir.path(), &server.origin());
    cfg.debug_cwd = Some("/files".into());
    let agent = within("start", Agent::start(cfg)).await.unwrap();

    let outcome = within("submit", agent.submit("write it", "r1", None))
        .await
        .unwrap();
    assert_eq!(outcome, SubmitOutcome::Parked);
    let card = card_for(&agent.approvals().pending().unwrap(), "@notes.md");
    agent
        .approvals()
        .answer(&card.id, ApprovalAnswer::Allow(GrantScope::Once))
        .await
        .unwrap();
    let wake = within("resume", agent.resume()).await.unwrap();
    assert!(!wake.active, "{wake:?}");
    let written = dir.path().join("vfs/files/@notes.md");
    assert_eq!(std::fs::read_to_string(written).unwrap(), "hi");
    let results = tool_results(&agent).await;
    assert!(
        results.iter().any(|t| t.contains("Successfully wrote")),
        "{results:?}"
    );
}

/// B2: an approval whose task ends (here: the turn is aborted) stops being pending.
#[tokio::test]
async fn task_end_cancels_pending() {
    let server = server(TOOL_WRITE).await;
    let dir = tempfile::tempdir().unwrap();
    let agent = start(dir.path(), &server).await;
    let outcome = within("submit", agent.submit("write it", "r1", None))
        .await
        .unwrap();
    assert_eq!(outcome, SubmitOutcome::Parked);
    the_card(&agent.approvals().pending().unwrap());

    agent.debug_call("agent", "debugAbort", "[]").await.unwrap();
    within("resume", agent.resume()).await.unwrap();
    assert!(agent.approvals().pending().unwrap().is_empty());
    assert!(!notes(dir.path()).exists());
    // Cancelled, not answered: nothing is left to deliver.
    assert!(offline_broker(dir.path()).undelivered().unwrap().is_empty());
}

/// B2: a bulk dismiss denies every pending approval once and wakes the parked calls, so stale
/// approvals cannot fill the cap.
#[tokio::test]
async fn dismiss_all_denies_pending() {
    let server = server(TOOL_WRITE).await;
    let dir = tempfile::tempdir().unwrap();
    let agent = start(dir.path(), &server).await;
    let outcome = within("submit", agent.submit("write it", "r1", None))
        .await
        .unwrap();
    assert_eq!(outcome, SubmitOutcome::Parked);
    the_card(&agent.approvals().pending().unwrap());

    assert_eq!(agent.approvals().dismiss_all().await.unwrap(), 1);
    assert!(agent.approvals().pending().unwrap().is_empty());
    let wake = within("resume", agent.resume()).await.unwrap();
    assert!(!wake.active, "{wake:?}");
    assert!(!notes(dir.path()).exists());
    let results = tool_results(&agent).await;
    assert!(
        results.iter().any(|t| t.contains("CapabilityDenied")),
        "{results:?}"
    );
    assert!(offline_broker(dir.path()).undelivered().unwrap().is_empty());
}

async fn broker_check(agent: &Agent, args: Value) -> Value {
    let out = agent
        .debug_host_call("broker_check", Message::json(args.to_string()))
        .await
        .unwrap();
    serde_json::from_str(&out.json).unwrap()
}

/// P5: an invalid declared request is refused as `CapabilityDenied` and creates no approval.
/// A `nested` key (the old rule that a nested call never parks) is refused as an unknown
/// argument: a nested call asks like any other.
#[tokio::test]
async fn broker_check_refuses_nested_key() {
    let server = server(HELLO).await;
    let dir = tempfile::tempdir().unwrap();
    let agent = start(dir.path(), &server).await;
    let write = json!({"verb": "write", "path": "/fs/files/a"});

    for core in [
        json!({"kind": "core"}),
        json!({"kind": "core", "name": "grants"}),
    ] {
        let v = broker_check(
            &agent,
            json!({"taskId": "t1", "tool": "x", "requests": [core]}),
        )
        .await;
        assert_eq!(v["verdict"], "invalid", "{v}");
    }
    let v = broker_check(
        &agent,
        json!({"taskId": "t1", "tool": "x", "requests": [{"verb": "write", "path": "/fs/../a"}]}),
    )
    .await;
    assert_eq!(v["verdict"], "invalid", "{v}");
    // The card's tool name: 1-64 characters of [A-Za-z0-9_.-] (it opens the card's line);
    // anything else is refused, never cut, and files no card.
    let v = broker_check(
        &agent,
        json!({"taskId": "t1", "tool": "wri\nte", "requests": [write]}),
    )
    .await;
    assert_eq!(v["verdict"], "invalid", "{v}");
    for (task, tool, verdict) in [
        ("t9", "w".repeat(1000), "invalid"),
        ("t10", "w".repeat(65), "invalid"),
        ("t11", "w".repeat(64), "ask"),
    ] {
        let v = broker_check(
            &agent,
            json!({"taskId": task, "tool": tool, "requests": [write]}),
        )
        .await;
        assert_eq!(v["verdict"], verdict, "{v}");
    }
    let pending = agent.approvals().pending().unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].tool, "w".repeat(64));
    within("dismiss", agent.approvals().dismiss_all())
        .await
        .unwrap();

    // No `nested` rule: the key is refused, and no approval is filed.
    for nested in [true, false] {
        let args = json!({"taskId": "t1", "tool": "write", "requests": [write], "nested": nested});
        let err = agent
            .debug_host_call("broker_check", Message::json(args.to_string()))
            .await
            .unwrap_err()
            .to_string();
        assert!(err.contains("unknown field `nested`"), "{err}");
    }
    assert!(agent.approvals().pending().unwrap().is_empty());
    let v = broker_check(
        &agent,
        json!({"taskId": "t1", "tool": "write", "requests": [{"verb": "write", "path": "/fs/inbox/a"}]}),
    )
    .await;
    assert_eq!(
        v,
        json!({"verdict": "deny", "capability": "write /fs/inbox/a", "reason": "default"})
    );
    assert!(agent.approvals().pending().unwrap().is_empty());

    let v = broker_check(
        &agent,
        json!({"taskId": "t1", "tool": "write", "requests": [write], "agentSays": "please"}),
    )
    .await;
    assert_eq!(v["verdict"], "ask", "{v}");
    let pending = agent.approvals().pending().unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(v["approvalId"], pending[0].id.0.as_str());
    assert_eq!(pending[0].agent_says.as_deref(), Some("please"));
}

/// One model response calling tool `name` with `input` (`toolu_rg`), in the shape of
/// `anthropic_tool_write.sse`.
fn tool_use(name: &str, input: Value) -> String {
    let start = json!({"type": "content_block_start", "index": 0,
        "content_block": {"type": "tool_use", "id": "toolu_rg", "name": name, "input": {}}});
    let delta = json!({"type": "content_block_delta", "index": 0,
        "delta": {"type": "input_json_delta", "partial_json": input.to_string()}});
    let events = [
        (
            "message_start",
            json!({"type": "message_start", "message": {"id": "msg_0", "type": "message", "role": "assistant", "model": "claude-haiku-5-5", "content": [], "stop_reason": null, "stop_sequence": null, "usage": {"input_tokens": 10, "output_tokens": 0}}}),
        ),
        ("content_block_start", start),
        ("content_block_delta", delta),
        (
            "content_block_stop",
            json!({"type": "content_block_stop", "index": 0}),
        ),
        (
            "message_delta",
            json!({"type": "message_delta", "delta": {"stop_reason": "tool_use", "stop_sequence": null}, "usage": {"output_tokens": 12}}),
        ),
        ("message_stop", json!({"type": "message_stop"})),
    ];
    events
        .iter()
        .map(|(ev, data)| format!("event: {ev}\ndata: {data}\n\n"))
        .collect()
}

/// `fetch(url)` from JS on the live runtime: `"<status> <body>"`, or the error message.
async fn js_fetch(agent: &Agent, url: &str) -> String {
    let body = format!(
        "try {{ const r = await fetch({}); return `${{r.status}} ${{await r.text()}}`; }} \
         catch (e) {{ return String(e && e.message); }}",
        json!(url)
    );
    let out = agent.debug_eval(&body).await.unwrap();
    serde_json::from_str::<String>(&out).unwrap()
}

/// The model asks to read `/net/<origin>/` with `request_grant`; the card carries its reason, and
/// an `Allow(Always)` answer mints the grant a later `fetch` uses.
#[tokio::test]
async fn request_grant_flow() {
    let docs = ScriptedServer::start(vec![(
        "/docs",
        vec![vec![Step::Chunk(b"ok".to_vec()), Step::End]],
    )])
    .await;
    let origin = docs.origin();
    let call = tool_use(
        "request_grant",
        json!({"capability": {"verb": "read", "path": common::net(&origin).as_str()}, "reason": "fetch docs"}),
    );
    let server = server(&call).await;
    let dir = tempfile::tempdir().unwrap();
    let agent = start(dir.path(), &server).await;
    let url = format!("{origin}/docs");
    let before = js_fetch(&agent, &url).await;
    assert!(before.starts_with("Capability"), "{before}");

    let outcome = within("submit", agent.submit("get the docs", "r1", None))
        .await
        .unwrap();
    assert_eq!(outcome, SubmitOutcome::Parked);
    let pending = agent.approvals().pending().unwrap();
    assert_eq!(pending.len(), 1, "{pending:?}");
    let card = &pending[0];
    assert_eq!(card.tool, "request_grant");
    assert_eq!(card.agent_says.as_deref(), Some("fetch docs"));
    assert_eq!(card.request.path().family_root(), common::net(&origin));
    // A lease would end with this call, unused: the card takes no `Allow(Once)`.
    assert!(!card.once_allowed);
    let err = agent
        .approvals()
        .answer(&card.id, ApprovalAnswer::Allow(GrantScope::Once))
        .await
        .unwrap_err();
    assert!(
        matches!(err, BrokerError::OnceNotAllowed(ref id) if *id == card.id.0),
        "{err}"
    );
    assert_eq!(agent.approvals().pending().unwrap().len(), 1);

    agent
        .approvals()
        .answer(&card.id, ApprovalAnswer::Allow(GrantScope::Always))
        .await
        .unwrap();
    let wake = within("resume", agent.resume()).await.unwrap();
    assert!(!wake.active, "{wake:?}");
    assert_eq!(
        tool_results(&agent).await,
        vec!["The user answered. Retry the original call.".to_string()]
    );
    // The row's tool view shows what was asked for (`details.asked`): the answer may have
    // been narrower (final review #4).
    assert_eq!(
        common::tool_details(&agent).await.last(),
        Some(&json!({
            "capability": format!("read {}", common::net(&origin)),
            "asked": format!("Asked for read {}", common::net(&origin)),
            "_pidroid": {"ext": "request-grant", "ver": "1.0.0"},
        }))
    );
    assert_eq!(
        assistant_last(&agent.transcript().await.unwrap()),
        "Hello there."
    );
    assert_eq!(js_fetch(&agent, &url).await, "200 ok");
    assert!(agent.approvals().pending().unwrap().is_empty());
}

/// P5: a capability that is not grantable (`core`, which no schema variant has) or does not
/// validate in Rust (an `ftp` origin) gives an error result; no approval is created.
#[tokio::test]
async fn request_grant_core_only_refused() {
    let core = tool_use(
        "request_grant",
        json!({"capability": {"kind": "core", "name": "grants"}, "reason": "admin"}),
    );
    let bad = tool_use(
        "request_grant",
        json!({"capability": {"verb": "read", "url": "ftp://example.com/"}, "reason": "x"}),
    );
    let server = ScriptedServer::start(vec![(
        "/v1/messages",
        vec![script(&core), script(HELLO), script(&bad), script(HELLO)],
    )])
    .await;
    let dir = tempfile::tempdir().unwrap();
    let agent = start(dir.path(), &server).await;

    let refusals = [
        // The tool's schema refuses it before the gate runs.
        "Validation failed for tool \"request_grant\"",
        // Rust's validation is authoritative: the schema accepts any origin string.
        "CapabilityDenied: invalid capability request",
    ];
    for (i, want) in refusals.into_iter().enumerate() {
        let outcome = within("submit", agent.submit("grant it", &format!("r{i}"), None))
            .await
            .unwrap();
        assert_eq!(outcome, SubmitOutcome::Answered);
        assert!(agent.approvals().pending().unwrap().is_empty());
        let results = tool_results(&agent).await;
        assert_eq!(results.len(), i + 1, "{results:?}");
        assert!(results[i].contains(want), "{results:?}");
        assert!(!results[i].contains("The user answered"), "{results:?}");
    }
}

/// No host function lets JS answer approvals, set grants or read secrets: the table is
/// pinned to `fixtures/host_table.txt`.
#[tokio::test]
async fn no_host_fn_answers_approvals() {
    let server = server(HELLO).await;
    let dir = tempfile::tempdir().unwrap();
    let agent = start(dir.path(), &server).await;
    let names = agent.debug_host_names().await;
    let pinned: Vec<String> = include_str!("fixtures/host_table.txt")
        .lines()
        .map(str::to_string)
        .collect();
    assert_eq!(names, pinned);
    for n in &names {
        for bad in ["answer", "grant_set", "secret", "approve"] {
            assert!(!n.contains(bad), "host fn {n} matches {bad}");
        }
    }
}

/// The card's tool name refuses control, format (Cf: bidi overrides, zero-width) and line
/// or paragraph separator characters (as every name outside [A-Za-z0-9_.-]), and so do capability fields shown on the card (a
/// path). The agent's text has its line breaks and tabs turned into spaces and refuses the
/// rest. A refusal creates nothing.
#[tokio::test]
async fn card_text_refuses_format_characters() {
    let server = server(HELLO).await;
    let dir = tempfile::tempdir().unwrap();
    let agent = start(dir.path(), &server).await;
    let write = json!({"verb": "write", "path": "/fs/files/a"});
    let bidi_path = json!({"verb": "write", "path": "/fs/files/a\u{202E}gpj.exe"});
    for (tool, says, req) in [
        ("wri\u{202E}te", "ok", &write),
        ("wri\u{200B}te", "ok", &write),
        ("wri\u{2028}te", "ok", &write),
        ("write", "fine\u{202E}txt.exe", &write),
        ("write", "zero\u{200B}width", &write),
        ("write", "bell\u{7}", &write),
        ("write", "ok", &bidi_path),
    ] {
        let v = broker_check(
            &agent,
            json!({"taskId": "t1", "tool": tool, "requests": [req], "agentSays": says}),
        )
        .await;
        assert_eq!(v["verdict"], "invalid", "{tool:?} {says:?}: {v}");
    }
    assert!(agent.approvals().pending().unwrap().is_empty());

    let v = broker_check(
        &agent,
        json!({"taskId": "t2", "tool": "write", "requests": [write],
               "agentSays": "line\nbreak\r\ttab\u{2028}ls\u{2029}ps"}),
    )
    .await;
    assert_eq!(v["verdict"], "ask", "{v}");
    let pending = agent.approvals().pending().unwrap();
    assert_eq!(
        pending[0].agent_says.as_deref(),
        Some("line break  tab ls ps")
    );
}

/// `Deny(Once)` is an answer a `request_grant` card takes: the call is blocked.
#[tokio::test]
async fn request_grant_deny_once() {
    let call = tool_use(
        "request_grant",
        json!({"capability": {"verb": "read", "path": "/net/https/example.docs/"}, "reason": "docs"}),
    );
    let server = server(&call).await;
    let dir = tempfile::tempdir().unwrap();
    let agent = start(dir.path(), &server).await;
    let outcome = within("submit", agent.submit("get the docs", "r1", None))
        .await
        .unwrap();
    assert_eq!(outcome, SubmitOutcome::Parked);
    let pending = agent.approvals().pending().unwrap();
    assert_eq!(pending.len(), 1, "{pending:?}");
    agent
        .approvals()
        .answer(&pending[0].id, ApprovalAnswer::Deny(GrantScope::Once))
        .await
        .unwrap();
    let wake = within("resume", agent.resume()).await.unwrap();
    assert!(!wake.active, "{wake:?}");
    let results = tool_results(&agent).await;
    assert_eq!(results.len(), 1, "{results:?}");
    assert!(
        results[0].contains("Denied by the user: read /net/https/example.docs/"),
        "{results:?}"
    );
    assert!(agent.approvals().pending().unwrap().is_empty());
}

// ---- Plan 2c Task 4: a call's host calls ask on the card and wait ----

/// The page origin the extension tool fetches, rewritten to a loopback mock.
const PAGE: &str = "http://page.test";

/// An extension whose one tool, `get_page` (`replay`: `"safe"` or `"unsafe"`), declares
/// nothing and fetches `PAGE/a`, naming its call with its signal.
pub(crate) fn fetcher(replay: &str) -> pidroid_core::ext::Snapshot {
    common::inline(
        "fetcher",
        &format!(
            r#"import {{ defineExtension, defineTool }} from "@earendil-works/pi-durable";
import {{ obj }} from "@earendil-works/pi-schema";
export const E = defineExtension({{
  name: "fetcher",
  tools: [defineTool({{
    name: "get_page",
    description: "Fetches the page.",
    parameters: obj({{}}),
    replay: "{replay}",
    execute: async (_args, _api, context) => {{
      const r = await fetch("{PAGE}/a", {{ signal: context.abortSignal }});
      return {{ output: [{{ type: "text", text: `${{r.status}} ${{await r.text()}}` }}] }};
    }},
  }})],
}});
"#
        ),
    )
}

/// The model calls `get_page` once, then says hello; the page server answers `/a` once.
pub(crate) async fn fetcher_servers() -> (ScriptedServer, ScriptedServer) {
    let model = ScriptedServer::start(vec![(
        "/v1/messages",
        vec![script(&tool_use("get_page", json!({}))), script(HELLO)],
    )])
    .await;
    let page = vec![
        Step::Header("content-type", "text/plain".into()),
        Step::Chunk(b"hello page".to_vec()),
        Step::End,
    ];
    let pages = ScriptedServer::start(vec![("/a", vec![page])]).await;
    (model, pages)
}

pub(crate) fn fetcher_config(
    dir: &Path,
    model: &ScriptedServer,
    pages: &ScriptedServer,
) -> AgentConfig {
    let mut cfg = test_config(dir, &model.origin());
    cfg.origin_rewrites.push((PAGE.into(), pages.origin()));
    cfg
}

async fn start_with(cfg: AgentConfig) -> Agent {
    within("start", Agent::start(cfg)).await.unwrap()
}

/// Checks `card` is `get_page`'s card for `GET PAGE/a`.
fn assert_page_card(card: &PendingApproval) {
    assert_eq!(card.tool, "get_page");
    assert_eq!(card.request.path().family_root(), common::net(PAGE));
    assert_eq!(card.request.verb(), Verb::Read);
    assert_eq!(card.request.method(), Some("GET"));
    assert_eq!(card.request.url(), Some(format!("{PAGE}/a").as_str()));
}

/// The rows in the data directory's `approvals` table.
pub(crate) fn approval_rows(dir: &Path) -> i64 {
    let db = rusqlite::Connection::open(dir.join("policy/policy.db")).unwrap();
    db.query_row("SELECT COUNT(*) FROM approvals", [], |r| r.get(0))
        .unwrap()
}

/// Submits the turn, which parks once its call's fetch waits on a card (plan 2c Task 6: the
/// call's task is blocked, `isParked`), and closes the agent while the fetch waits on it.
/// Returns the card.
async fn close_while_waiting(agent: Agent) -> PendingApproval {
    let card = submit_parks_on_card(&agent).await;
    within("close", agent.close()).await.unwrap();
    card
}

/// Submits the turn and expects `Parked` while its call's fetch waits on the one card, which
/// it returns.
pub(crate) async fn submit_parks_on_card(agent: &Agent) -> PendingApproval {
    let outcome = within("submit", agent.submit("get it", "r1", None))
        .await
        .unwrap();
    assert_eq!(outcome, SubmitOutcome::Parked);
    let pending = agent.approvals().pending().unwrap();
    assert_eq!(pending.len(), 1, "{pending:?}");
    assert_eq!(
        agent.approvals().waiting_tasks(),
        vec![pending[0].task_id.clone()],
        "the fetch waits on the card"
    );
    pending.into_iter().next().unwrap()
}

/// A tool that declares nothing still gets a lease token from its gate: its fetch asks on the
/// call's own card and waits, `Allow(Once)` lets it run, and the token's leases end with the
/// call.
#[tokio::test]
async fn undeclared_tool_call_gets_token_and_ends() {
    let dir = tempfile::tempdir().unwrap();
    common::install(dir.path(), &[fetcher("safe")]);
    let (model, pages) = fetcher_servers().await;
    let agent = start_with(fetcher_config(dir.path(), &model, &pages)).await;

    let card = submit_parks_on_card(&agent).await;
    assert!(
        pages.requests().is_empty(),
        "nothing fetched before the answer"
    );
    agent
        .approvals()
        .answer(&card.id, ApprovalAnswer::Allow(GrantScope::Once))
        .await
        .unwrap();
    let wake = within("resume", agent.resume()).await.unwrap();
    assert!(!wake.active, "{wake:?}");
    assert_page_card(&card);
    assert_eq!(pages.requests().len(), 1);
    let results = tool_results(&agent).await;
    assert!(results.iter().any(|t| t == "200 hello page"), "{results:?}");
    assert_eq!(approval_rows(dir.path()), 1);

    // The call ended: its once lease is gone, so its task id asks again.
    let request = common::page_request("GET", &format!("{PAGE}/a"));
    let v = common::gate(&agent, &card.task_id, json!([request])).await;
    assert_eq!(v["verdict"], "ask", "{v}");
    within("close", agent.close()).await.unwrap();
}

/// A replay-safe call stopped while its fetch waits, answered `Allow(Once)` while PiDroid is
/// stopped: the rerun's identical request proceeds on that answer, with no second card.
#[tokio::test]
async fn rerun_reuses_answer_given_while_stopped() {
    let dir = tempfile::tempdir().unwrap();
    common::install(dir.path(), &[fetcher("safe")]);
    let (model, pages) = fetcher_servers().await;
    let cfg = || fetcher_config(dir.path(), &model, &pages);
    let card = close_while_waiting(start_with(cfg()).await).await;
    assert_page_card(&card);
    assert!(pages.requests().is_empty());
    {
        let channel = ApprovalChannel::offline(offline_broker(dir.path()));
        channel
            .answer(&card.id, ApprovalAnswer::Allow(GrantScope::Once))
            .await
            .unwrap();
    }

    let agent = restart(dir.path(), cfg).await;
    let wake = within("resume", agent.resume()).await.unwrap();
    assert!(!wake.active, "{wake:?}");
    assert_eq!(pages.requests().len(), 1);
    let results = tool_results(&agent).await;
    assert!(results.iter().any(|t| t == "200 hello page"), "{results:?}");
    assert_eq!(approval_rows(dir.path()), 1, "no second card");
    assert!(agent.approvals().pending().unwrap().is_empty());
    assert!(offline_broker(dir.path()).undelivered().unwrap().is_empty());
    within("close", agent.close()).await.unwrap();
}

/// A replay-safe call stopped while its fetch waits, not answered: the rerun's identical
/// request waits on the same card, which an answer then releases.
#[tokio::test]
async fn rerun_waits_on_same_pending_card() {
    let dir = tempfile::tempdir().unwrap();
    common::install(dir.path(), &[fetcher("safe")]);
    let (model, pages) = fetcher_servers().await;
    let cfg = || fetcher_config(dir.path(), &model, &pages);
    let card = close_while_waiting(start_with(cfg()).await).await;

    let agent = restart(dir.path(), cfg).await;
    let (wake, ()) = tokio::join!(within("resume", agent.resume()), async {
        // The rerun's fetch waits: it reaches the card the first run filed.
        within("the rerun waits", async {
            while !agent.approvals().waiting_tasks().contains(&card.task_id) {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await;
        assert_eq!(agent.approvals().pending().unwrap(), vec![card.clone()]);
        assert_eq!(approval_rows(dir.path()), 1);
        assert!(pages.requests().is_empty());
        agent
            .approvals()
            .answer(&card.id, ApprovalAnswer::Allow(GrantScope::Once))
            .await
            .unwrap();
    });
    assert!(!wake.unwrap().active);
    // That resume may have returned while the rerun waited on the card (plan 2c Task 7); this
    // one runs the answered call to its end.
    let wake = within("resume", agent.resume()).await.unwrap();
    assert!(!wake.active && !wake.waiting_on_user, "{wake:?}");
    assert_eq!(pages.requests().len(), 1);
    let results = tool_results(&agent).await;
    assert!(results.iter().any(|t| t == "200 hello page"), "{results:?}");
    assert_eq!(approval_rows(dir.path()), 1);
    within("close", agent.close()).await.unwrap();
}

/// A replay-unsafe call stopped while its fetch waits is not run again: it ends `interrupted`
/// and its card is cancelled. An answer given while stopped finds no call to deliver to.
#[tokio::test]
async fn unsafe_tool_interrupted_cancels_card() {
    for answer_while_stopped in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        common::install(dir.path(), &[fetcher("unsafe")]);
        let (model, pages) = fetcher_servers().await;
        let cfg = || fetcher_config(dir.path(), &model, &pages);
        let card = close_while_waiting(start_with(cfg()).await).await;
        if answer_while_stopped {
            let channel = ApprovalChannel::offline(offline_broker(dir.path()));
            channel
                .answer(&card.id, ApprovalAnswer::Allow(GrantScope::Once))
                .await
                .unwrap();
        }

        let agent = restart(dir.path(), cfg).await;
        let wake = within("resume", agent.resume()).await.unwrap();
        assert!(!wake.active, "{wake:?}");
        let results = tool_results(&agent).await;
        assert!(
            results
                .iter()
                .any(|t| t.contains("Tool get_page was interrupted")),
            "{results:?}"
        );
        assert!(pages.requests().is_empty(), "the call did not run again");
        assert!(
            agent.approvals().pending().unwrap().is_empty(),
            "card cancelled"
        );
        assert_eq!(approval_rows(dir.path()), 1);
        assert!(offline_broker(dir.path()).undelivered().unwrap().is_empty());
        within("close", agent.close()).await.unwrap();
    }
}

// ---- Plan 2c Task 7: a call waiting on its card counts as idle, with a clean suspend ----

/// An `App` over the fetcher's config, re-checking its wait every 200 ms.
fn fetcher_app(cfg: AgentConfig) -> (Arc<App>, Arc<RecordingPlatform>) {
    let mut cfg = cfg;
    cfg.debug_wake_recheck_ms = Some(200);
    let platform = RecordingPlatform::new();
    (App::new(AppConfig::new(cfg, platform.clone())), platform)
}

/// Starts `app` and submits the turn, which parks on the fetch's card (returned).
async fn app_submit_parks_on_card(app: &Arc<App>) -> PendingApproval {
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    let outcome = within("submit", app.submit("get it", "r1")).await.unwrap();
    assert_eq!(outcome, SubmitOutcome::Parked);
    let pending = app.pending_approvals().await.unwrap();
    assert_eq!(pending.len(), 1, "{pending:?}");
    pending.into_iter().next().unwrap()
}

/// Waits until a tool result of the app's agent is `want`.
async fn app_result(app: &App, want: &str) {
    within("the call's result", async {
        loop {
            if let Ok(results) = app.with_agent(async |a| tool_results(a).await).await {
                if results.iter().any(|t| t == want) {
                    return;
                }
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
}

/// A replay-safe extension's undeclared fetch waiting on its card: the call counts as idle (the
/// plan is off) and, with no UI, `App` closes the agent cleanly, keeping the card. The answer
/// reopens it: the call reruns and its identical request proceeds on that answer.
#[tokio::test]
async fn blocked_fetch_reports_idle_and_suspends() {
    let dir = tempfile::tempdir().unwrap();
    common::install(dir.path(), &[fetcher("safe")]);
    let (model, pages) = fetcher_servers().await;
    let (app, _platform) = fetcher_app(fetcher_config(dir.path(), &model, &pages));
    let card = app_submit_parks_on_card(&app).await;
    assert_page_card(&card);
    // Closed, then the plan applied: the service stops only after the close has returned.
    within("suspended", async {
        while !app.debug_suspended() || app.last_plan().is_none_or(|p| p.service) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    assert_eq!(app.last_plan(), Some(WakePlan::OFF));
    assert_eq!(app.status(), AppStatus::Running);
    // The close aborted the waiting fetch but kept its card for the rerun (Task 5 O1).
    assert_eq!(
        offline_broker(dir.path()).pending().unwrap(),
        vec![card.clone()]
    );
    assert!(pages.requests().is_empty());

    within(
        "answer",
        app.answer_approval(&card.id.0, ApprovalAnswer::Allow(GrantScope::Once)),
    )
    .await
    .unwrap();
    app_result(&app, "200 hello page").await;
    assert_eq!(pages.requests().len(), 1);
    assert_eq!(approval_rows(dir.path()), 1, "no second card");
    let restarts = app.with_agent(async |a| a.restart_count().await).await;
    assert_eq!(restarts.unwrap().unwrap(), 0);
    within("shutdown", app.shutdown()).await.unwrap();
}

/// A replay-unsafe call waiting on its card still counts as idle, but PiDroid never closes it:
/// a close would end it `interrupted` (owner answer 6). The answer lets it run on.
#[tokio::test]
async fn unsafe_blocked_call_never_suspended() {
    let dir = tempfile::tempdir().unwrap();
    common::install(dir.path(), &[fetcher("unsafe")]);
    let (model, pages) = fetcher_servers().await;
    let (app, _platform) = fetcher_app(fetcher_config(dir.path(), &model, &pages));
    let card = app_submit_parks_on_card(&app).await;
    within("idle", async {
        loop {
            let wake = app
                .with_agent(async |a| *a.wake_state().borrow())
                .await
                .unwrap();
            if wake.waiting_on_user && app.last_plan() == Some(WakePlan::OFF) {
                assert!(!wake.suspendable, "{wake:?}");
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    // Time for any close to have happened.
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert!(!app.debug_suspended());
    within(
        "answer",
        app.answer_approval(&card.id.0, ApprovalAnswer::Allow(GrantScope::Once)),
    )
    .await
    .unwrap();
    app_result(&app, "200 hello page").await;
    assert_eq!(pages.requests().len(), 1);
    within("shutdown", app.shutdown()).await.unwrap();
}

/// Task 5 O2 / Task 6 M1: an answer given from another thread, then a resume at once. The
/// answer's delivery hands the runtime the updated waiting set, so the resume does not take the
/// answered call for one still waiting on the user: it returns once the call's work is done.
#[tokio::test(flavor = "multi_thread")]
async fn resume_right_after_answer_from_another_thread() {
    let dir = tempfile::tempdir().unwrap();
    common::install(dir.path(), &[fetcher("safe")]);
    let (model, pages) = fetcher_servers().await;
    let agent = start_with(fetcher_config(dir.path(), &model, &pages)).await;
    let card = submit_parks_on_card(&agent).await;
    let wake = within("resume", agent.resume()).await.unwrap();
    assert!(wake.waiting_on_user && !wake.active, "{wake:?}");

    let channel = agent.approvals();
    let rt = tokio::runtime::Handle::current();
    let id = card.id.clone();
    within(
        "answer on another thread",
        tokio::task::spawn_blocking(move || {
            rt.block_on(channel.answer(&id, ApprovalAnswer::Allow(GrantScope::Once)))
        }),
    )
    .await
    .unwrap()
    .unwrap();
    let wake = within("resume", agent.resume()).await.unwrap();
    assert!(!wake.active && !wake.waiting_on_user, "{wake:?}");
    let results = tool_results(&agent).await;
    assert!(results.iter().any(|t| t == "200 hello page"), "{results:?}");
    assert_eq!(pages.requests().len(), 1);
    within("close", agent.close()).await.unwrap();
}

/// The card's line and details as `pending` gives them (app-test fix-ups Task 6): one line
/// naming the host, bold at its own place, and the full URL once. A hop pinned to a LAN
/// device, local-network or not, says the device is on the local network (preflight P19).
#[tokio::test]
async fn pending_what_and_details() {
    use pidroid_core::broker::{GateVerdict, HopPin};

    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("policy")).unwrap();
    let b = offline_broker(dir.path());
    let net = |url: &str, method: &str| Request::net(method, url).unwrap();
    let ask = |task: &str, tool: &str, req: &Request| {
        let v = b
            .gate(task, None, None, tool, std::slice::from_ref(req), None)
            .unwrap();
        assert!(matches!(v, GateVerdict::Ask { .. }), "{v:?}");
    };
    ask(
        "get",
        "web_fetch",
        &net("https://www.google.com/search?q=x", "GET"),
    );
    ask(
        "post",
        "web_fetch",
        &net("https://api.example.com/v1", "POST"),
    );
    ask(
        "fs",
        "write",
        &Request::fs(Verb::Write, "/files/notes.md").unwrap(),
    );
    // Hops pinned to 192.168.1.5, as egress's redirect loop files them: a local-network hop
    // and a same-origin hop inside the pinned device.
    let mut askers = Vec::new();
    for (task, local) in [("local", true), ("pinned", false)] {
        let GateVerdict::Allow { lease } =
            b.gate(task, None, None, "web_fetch", &[], None).unwrap()
        else {
            panic!("expected Allow");
        };
        let mut waiting = b.subscribe_waiting();
        let req = net("http://192.168.1.5/admin", "GET");
        let pin = HopPin {
            ip: "192.168.1.5".parse().unwrap(),
            local,
        };
        let b2 = b.clone();
        askers.push(tokio::spawn(async move {
            b2.ask(&req, None, Some(&lease), Some(pin)).await
        }));
        let task = task.to_owned();
        waiting
            .wait_for(|t| t.iter().any(|t| *t == task))
            .await
            .unwrap();
    }

    let cards: Vec<(String, String, Option<String>, Vec<(String, String)>)> = b
        .pending()
        .unwrap()
        .into_iter()
        .map(|p| {
            let bold = p.what_host.clone().map(|r| p.what[r].to_owned());
            let details = pidroid_core::broker::card::card_details(&p.request, p.pinned_ip);
            (p.task_id, p.what, bold, details)
        })
        .collect();
    let url = |u: &str| vec![("url".to_owned(), u.to_owned())];
    let want = [
        (
            "get",
            "web_fetch wants to open a page on www.google.com",
            Some("www.google.com"),
            url("https://www.google.com/search?q=x"),
        ),
        (
            "post",
            "web_fetch wants to send requests that can change things at api.example.com",
            Some("api.example.com"),
            vec![
                ("method".to_owned(), "POST".to_owned()),
                ("url".to_owned(), "https://api.example.com/v1".to_owned()),
            ],
        ),
        (
            "fs",
            "write wants to change or delete files at /files/notes.md",
            Some("/files/notes.md"),
            vec![],
        ),
        (
            "local",
            "web_fetch wants to open a page on a device on your local network: \
             192.168.1.5 (192.168.1.5)",
            Some("192.168.1.5 (192.168.1.5)"),
            url("http://192.168.1.5/admin (192.168.1.5)"),
        ),
        (
            "pinned",
            "web_fetch wants to open a page on a device on your local network: \
             192.168.1.5 (192.168.1.5)",
            Some("192.168.1.5 (192.168.1.5)"),
            url("http://192.168.1.5/admin (192.168.1.5)"),
        ),
    ]
    .map(|(t, w, h, d)| (t.to_owned(), w.to_owned(), h.map(str::to_owned), d));
    assert_eq!(cards, want);
    for a in askers {
        a.abort();
    }
}

/// An app held awake by core work does not close the agent for waiting on the user; it does once the
/// hold is dropped.
#[tokio::test]
async fn a_held_app_is_not_suspended() {
    let dir = tempfile::tempdir().unwrap();
    common::install(dir.path(), &[fetcher("safe")]);
    let (model, pages) = fetcher_servers().await;
    let cfg = fetcher_config(dir.path(), &model, &pages);
    let holds = cfg.awake.clone();
    let hold = holds.hold();
    let (app, _platform) = fetcher_app(cfg);
    app_submit_parks_on_card(&app).await;
    within("idle", async {
        loop {
            let wake = app
                .with_agent(async |a| *a.wake_state().borrow())
                .await
                .unwrap();
            if wake.waiting_on_user {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    // Time for any close to have happened.
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert!(!app.debug_suspended());
    assert!(app.last_plan().unwrap().service);
    drop(hold);
    within("suspended", async {
        while !app.debug_suspended() || app.last_plan().is_none_or(|p| p.service) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    within("shutdown", app.shutdown()).await.unwrap();
}
