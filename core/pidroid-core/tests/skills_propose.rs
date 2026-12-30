//! Plan 2d Task 6 (owner answer 3): `propose_skill`. The agent drafts a skill under
//! `/workspace/skill-drafts/<name>/`, Rust snapshots the draft and stages it, in `policy.db`, with the
//! card the user sees in the Inbox; **Add** writes exactly that snapshot to `/files/skills/<name>`
//! (replacing the folder there in one swap), reads it back and records it reviewed and on;
//! **Dismiss** drops it. At most eight wait at once, and they outlive a restart.

use crate::common;

use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use common::test_config;
use pidroid_core::agent::Agent;
use pidroid_core::app::{App, AppConfig, AppStatus};
use pidroid_core::runtime::Message;
use pidroid_core::skills::{SkillKey, SkillState, Skills};
use pidroid_core::ui::api::types::{UiDiffOf, UiInbox, UiSkillProposal};
use pidroid_core::vfs::{Vfs, WatchBackend};
use pidroid_core::waker::RecordingPlatform;
use serde_json::{json, Value};
use test_support::{ScriptedServer, Step};

const HELLO: &str = include_str!("fixtures/anthropic_hello.sse");
const TRIP_MD: &str = "---\nname: trip\ndescription: Plans a trip.\n---\nPack light.\n";
const NOTES: &str = "- passport\n";
const PROPOSED: &str = "Proposed skill trip; the user reviews it in the Inbox.";

async fn within<T>(what: &str, f: impl Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(120), f)
        .await
        .unwrap_or_else(|_| panic!("{what} did not finish within 120 s"))
}

fn script(fixture: &str) -> Vec<Step> {
    let mut steps: Vec<Step> = fixture
        .split_inclusive("\n\n")
        .map(|ev| Step::Chunk(ev.as_bytes().to_vec()))
        .collect();
    steps.push(Step::End);
    steps
}

/// One Anthropic SSE answer that makes `calls`, in order, each a `tool_use` block of its own.
fn tool_calls_sse(calls: &[(&str, Value)]) -> String {
    let ev = |t: &str, d: Value| format!("event: {t}\ndata: {d}\n\n");
    let mut out = vec![ev(
        "message_start",
        json!({"type":"message_start","message":{"id":"msg_0","type":"message","role":"assistant","model":"claude-haiku-5-5","content":[],"stop_reason":null,"stop_sequence":null,"usage":{"input_tokens":10,"output_tokens":0}}}),
    )];
    for (i, (tool, input)) in calls.iter().enumerate() {
        out.push(ev(
            "content_block_start",
            json!({"type":"content_block_start","index":i,"content_block":{"type":"tool_use","id":format!("toolu_{}", i + 1),"name":tool,"input":{}}}),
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

/// A model whose turn `i` makes `turns[i]`'s calls and then says hello; later turns say hello.
async fn model(turns: &[Vec<(&str, Value)>]) -> ScriptedServer {
    let mut scripts: Vec<Vec<Step>> = turns
        .iter()
        .flat_map(|calls| [script(&tool_calls_sse(calls)), script(HELLO)])
        .collect();
    scripts.extend((0..6).map(|_| script(HELLO)));
    ScriptedServer::start(vec![("/v1/messages", scripts)]).await
}

fn propose(name: &str) -> Vec<(&'static str, Value)> {
    vec![("propose_skill", json!({ "name": name }))]
}

async fn running(dir: &Path, server: &ScriptedServer) -> Arc<App> {
    let app = App::new(AppConfig::new(
        test_config(dir, &server.origin()),
        RecordingPlatform::new(),
    ));
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    app
}

/// `/workspace/skill-drafts/<name>` on disk.
fn draft(dir: &Path, name: &str) -> PathBuf {
    dir.join("vfs/workspace/skill-drafts").join(name)
}

/// `/files/skills/<name>` on disk.
fn skill(dir: &Path, name: &str) -> PathBuf {
    dir.join("vfs/files/skills").join(name)
}

/// Writes `files` (relative path → contents) under `at`.
fn write_files(at: &Path, files: &[(&str, &[u8])]) {
    for (rel, bytes) in files {
        let p = at.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, bytes).unwrap();
    }
}

fn trip_draft(dir: &Path) {
    write_files(
        &draft(dir, "trip"),
        &[
            ("SKILL.md", TRIP_MD.as_bytes()),
            ("references/notes.md", NOTES.as_bytes()),
            ("scripts/pack.py", b"print('pack')\n"),
        ],
    );
}

/// Every regular file under `at`, relative path → bytes.
fn tree(at: &Path) -> Vec<(String, Vec<u8>)> {
    let mut out = vec![];
    for e in walkdir::WalkDir::new(at).sort_by_file_name() {
        let e = e.unwrap();
        if e.file_type().is_file() {
            let rel = e
                .path()
                .strip_prefix(at)
                .unwrap()
                .to_str()
                .unwrap()
                .to_owned();
            out.push((rel, std::fs::read(e.path()).unwrap()));
        }
    }
    out
}

/// The names in `/files/skills`.
fn skills_dir(dir: &Path) -> Vec<String> {
    let mut l: Vec<String> = std::fs::read_dir(dir.join("vfs/files/skills"))
        .map(|r| {
            r.map(|e| e.unwrap().file_name().into_string().unwrap())
                .collect()
        })
        .unwrap_or_default();
    l.sort();
    l
}

async fn tool_results(app: &App) -> Vec<String> {
    app.with_agent(async |a| agent_results(a).await)
        .await
        .unwrap()
}

async fn agent_results(agent: &Agent) -> Vec<String> {
    let out = agent
        .debug_call("agent", "debugToolResults", "[]")
        .await
        .unwrap();
    serde_json::from_str::<Vec<String>>(&out).unwrap()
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

/// Submits a turn (the model proposes) and returns the one skill card.
async fn proposed(app: &App) -> UiSkillProposal {
    within("submit", app.submit_text("propose it", vec![]))
        .await
        .unwrap();
    let inbox = inbox_until(app, "a skill card", |i| i.skills.len() == 1).await;
    inbox.skills[0].clone()
}

/// The whole diff of the skill proposal `id`, as the diff screen reads it: one line per source line.
async fn whole_diff(app: &App, id: &str) -> String {
    let of = diff_of(id);
    let summary = within("summary", app.diff_summary(of.clone()))
        .await
        .unwrap();
    let mut out = String::new();
    for n in 0..summary.chunks {
        let rows = within(
            "chunk",
            app.diff_chunk(of.clone(), summary.digest.clone(), n),
        )
        .await
        .unwrap();
        for row in rows {
            if !row.continued && !out.is_empty() {
                out.push('\n');
            }
            out.push_str(&row.text);
        }
    }
    out
}

fn diff_of(id: &str) -> UiDiffOf {
    UiDiffOf {
        kind: "skill_proposal".into(),
        id: id.into(),
        commit: None,
        path: None,
    }
}

/// The proposals of `agent`, once `n` of them have their diffs (a start compares them in the background).
async fn listed(agent: &Agent, n: usize) -> Vec<UiSkillProposal> {
    within("the proposals", async {
        loop {
            let proposals = agent.skills().proposals();
            if proposals.len() == n {
                return proposals;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
}

async fn state(app: &App, name: &str) -> SkillState {
    let key = SkillKey::User(name.into());
    app.with_agent(async |a| a.skills().state(&key))
        .await
        .unwrap()
}

#[tokio::test]
async fn propose_stages_snapshot_not_draft() {
    let dir = tempfile::tempdir().unwrap();
    trip_draft(dir.path());
    let server = model(&[propose("trip")]).await;
    let app = running(dir.path(), &server).await;
    let staged = tree(&draft(dir.path(), "trip"));
    let card = proposed(&app).await;
    assert_eq!(tool_results(&app).await.last().unwrap(), PROPOSED);
    assert_eq!(card.name, "trip");
    assert_eq!(card.description, "Plans a trip.");
    assert_eq!(card.skill_md.text, TRIP_MD);
    assert!(!card.skill_md.more);
    // The reader's calls give the file as it is: no marks, no headers.
    let of = UiDiffOf {
        path: Some("SKILL.md".into()),
        ..diff_of(&card.id)
    };
    let text = app.diff_summary(of.clone()).await.unwrap();
    assert_eq!(text.digest, card.skill_md.digest);
    let rows = app.diff_chunk(of, text.digest, 0).await.unwrap();
    let rows: Vec<&str> = rows.iter().map(|r| r.text.as_str()).collect();
    assert_eq!(rows, TRIP_MD.lines().collect::<Vec<_>>());
    let files: Vec<(String, i64)> = card
        .files
        .iter()
        .map(|f| (f.path.clone(), f.bytes))
        .collect();
    assert_eq!(
        files,
        vec![
            ("SKILL.md".to_string(), TRIP_MD.len() as i64),
            ("references/notes.md".to_string(), NOTES.len() as i64),
            ("scripts/pack.py".to_string(), 14),
        ]
    );
    assert_eq!(card.scripts, 1);
    assert!(!card.replaces);
    let diff = whole_diff(&app, &card.id).await;
    // A new skill's SKILL.md is what the preview shows, so the diff is of the other files.
    assert!(!diff.contains("SKILL.md"), "{diff}");
    assert!(!diff.contains("+Pack light."), "{diff}");
    assert!(diff.contains("+++ b/references/notes.md"), "{diff}");
    assert!(diff.contains("+- passport"), "{diff}");
    assert!(diff.contains("+++ b/scripts/pack.py"), "{diff}");
    assert_eq!(card.diff_unreadable, 0);
    assert_eq!(card.diff_rows, diff.lines().count() as i64);
    assert_eq!(card.preview.len() as i64, card.diff_rows);
    // Nothing is written before Add.
    assert!(!skill(dir.path(), "trip").exists());

    // The draft changes after the proposal: Add writes the snapshot, not the draft.
    write_files(
        &draft(dir.path(), "trip"),
        &[
            (
                "SKILL.md",
                b"---\nname: trip\ndescription: Changed.\n---\nX\n",
            ),
            ("new.md", b"n"),
        ],
    );
    within("add", app.answer_skill_proposal(card.id.clone(), true))
        .await
        .unwrap();
    assert_eq!(tree(&skill(dir.path(), "trip")), staged);
    assert_eq!(state(&app, "trip").await, SkillState::On);
    inbox_until(&app, "the card gone", |i| i.skills.is_empty()).await;
    // Used once.
    assert!(within("again", app.answer_skill_proposal(card.id, true))
        .await
        .is_err());
    assert_eq!(skills_dir(dir.path()), vec!["trip".to_string()]);
}

/// The `skills` section in effect at request `i` (`tests/skills.rs` `skills_section`).
fn skills_section(server: &ScriptedServer, i: usize) -> String {
    fn all_strings(v: &Value, out: &mut Vec<String>) {
        match v {
            Value::String(s) => out.push(s.clone()),
            Value::Array(a) => a.iter().for_each(|x| all_strings(x, out)),
            Value::Object(o) => o.values().for_each(|x| all_strings(x, out)),
            _ => {}
        }
    }
    let mut texts = vec![];
    for req in &server.requests()[..=i] {
        let body: Value = serde_json::from_slice(&req.body).unwrap();
        all_strings(&body["system"], &mut texts);
        all_strings(&body["messages"], &mut texts);
    }
    let text = texts
        .iter()
        .rev()
        .find(|t| t.contains("<skills>"))
        .unwrap_or_else(|| panic!("request {i} has no skills section"));
    let start = text.rfind("<skills>\n").unwrap();
    let end = start + text[start..].find("\n</skills>").unwrap() + "\n</skills>".len();
    text[start..end].to_string()
}

#[tokio::test]
async fn add_lists_skill_next_request() {
    let dir = tempfile::tempdir().unwrap();
    trip_draft(dir.path());
    let server = model(&[propose("trip")]).await;
    let app = running(dir.path(), &server).await;
    let card = proposed(&app).await;
    // Requests 0 and 1: the proposal's turn. Not listed before Add.
    assert!(!skills_section(&server, 1).contains("<name>trip</name>"));
    within("add", app.answer_skill_proposal(card.id, true))
        .await
        .unwrap();
    within("submit", app.submit_text("use it", vec![]))
        .await
        .unwrap();
    let section = skills_section(&server, 2);
    assert!(
        section.contains(
            "    <name>trip</name>\n    <description>Plans a trip.</description>\n    <location>/files/skills/trip/SKILL.md</location>"
        ),
        "{section}"
    );
}

/// F2: an update replaces the folder there in one swap: files only the old version had are
/// gone, and nothing is left beside it.
#[tokio::test]
async fn add_replaces_existing_skill() {
    let dir = tempfile::tempdir().unwrap();
    write_files(
        &skill(dir.path(), "trip"),
        &[
            (
                "SKILL.md",
                b"---\nname: trip\ndescription: Old.\n---\nPack heavy.\n",
            ),
            ("old-only.md", b"old"),
        ],
    );
    trip_draft(dir.path());
    let server = model(&[propose("trip")]).await;
    let app = running(dir.path(), &server).await;
    let card = proposed(&app).await;
    assert!(card.replaces);
    let diff = whole_diff(&app, &card.id).await;
    assert!(diff.contains("-Pack heavy."), "{diff}");
    assert!(diff.contains("+Pack light."), "{diff}");
    assert!(diff.contains("--- a/old-only.md"), "{diff}");
    within("update", app.answer_skill_proposal(card.id, true))
        .await
        .unwrap();
    assert_eq!(
        tree(&skill(dir.path(), "trip")),
        tree(&draft(dir.path(), "trip"))
    );
    assert_eq!(skills_dir(dir.path()), vec!["trip".to_string()]);
    assert_eq!(state(&app, "trip").await, SkillState::On);
}

#[tokio::test]
async fn dismiss_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    trip_draft(dir.path());
    let server = model(&[propose("trip")]).await;
    let app = running(dir.path(), &server).await;
    let card = proposed(&app).await;
    within("dismiss", app.answer_skill_proposal(card.id.clone(), false))
        .await
        .unwrap();
    inbox_until(&app, "the card gone", |i| i.skills.is_empty()).await;
    assert!(!skill(dir.path(), "trip").exists());
    assert_eq!(state(&app, "trip").await, SkillState::NeedsReview);
    assert!(
        within("add after", app.answer_skill_proposal(card.id, true))
            .await
            .is_err()
    );
    assert!(!skill(dir.path(), "trip").exists());
}

#[tokio::test]
async fn propose_refuses_bad_draft() {
    let dir = tempfile::tempdir().unwrap();
    let md = |name: &str, desc: &str| format!("---\nname: {name}\n{desc}---\nbody\n");
    write_files(&draft(dir.path(), "no-md"), &[("notes.md", b"x")]);
    write_files(
        &draft(dir.path(), "mismatch"),
        &[("SKILL.md", md("other", "description: D.\n").as_bytes())],
    );
    write_files(
        &draft(dir.path(), "no-desc"),
        &[("SKILL.md", md("no-desc", "").as_bytes())],
    );
    write_files(
        &draft(dir.path(), "big"),
        &[
            ("SKILL.md", md("big", "description: D.\n").as_bytes()),
            ("assets/big.bin", &vec![b'x'; 1024 * 1024 + 1]),
        ],
    );
    write_files(
        &draft(dir.path(), "a2ui"),
        &[("SKILL.md", md("a2ui", "description: D.\n").as_bytes())],
    );
    let calls: Vec<(&str, Value)> = [
        "missing",
        "no-md",
        "mismatch",
        "no-desc",
        "big",
        "Bad--Name",
        "a2ui",
    ]
    .iter()
    .map(|n| ("propose_skill", json!({ "name": n })))
    .collect();
    let server = model(&[calls]).await;
    let app = running(dir.path(), &server).await;
    within("submit", app.submit_text("propose them", vec![]))
        .await
        .unwrap();
    let results = tool_results(&app).await;
    let has = |needle: &str| {
        assert!(
            results.iter().any(|r| r.contains(needle)),
            "{needle:?} in {results:#?}"
        );
    };
    has("/workspace/skill-drafts/missing: no such directory");
    has("/workspace/skill-drafts/no-md: the draft has no SKILL.md");
    has("SKILL.md names the skill \"other\"; it must be mismatch, the draft folder's name");
    has("/workspace/skill-drafts/no-desc/SKILL.md: description is required");
    has("/workspace/skill-drafts/big: assets/big.bin: 1048577 bytes; a file may have at most 1048576");
    has("name contains invalid characters (must be lowercase a-z, 0-9, hyphens only)");
    has("name must not contain consecutive hyphens");
    has("a2ui is the name of a built-in skill");
    assert!(
        !results.iter().any(|r| r.starts_with("Proposed skill")),
        "{results:#?}"
    );
    let inbox = app.watch_inbox().borrow().clone();
    assert!(inbox.skills.is_empty(), "{inbox:?}");
    assert!(skills_dir(dir.path()).is_empty());
}

/// F16: only the `skills` built-in may propose a skill.
#[tokio::test]
async fn skill_propose_refuses_other_callers() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("config")).unwrap();
    let skills = Skills::open(&dir.path().join("config"), &dir.path().join("vfs")).unwrap();
    let vfs = Vfs::new(
        dir.path().join("vfs"),
        common::granted_broker(&[]),
        WatchBackend::Native,
    );
    trip_draft(dir.path());
    let f = skills.propose_host_fn(vfs);
    for args in [
        json!({"name": "trip"}),
        json!({"ext": "extension-install", "name": "trip"}),
        json!({"ext": 5, "name": "trip"}),
    ] {
        let res = f(Message::json(args.to_string())).await;
        assert!(
            matches!(&res, Err(e) if e.starts_with("BadHandle:")),
            "{args}: {res:?}"
        );
    }
    assert!(skills.proposals().is_empty());
}

/// At most eight proposals wait; a new one of a name already waiting replaces it.
#[tokio::test]
async fn at_most_eight_proposals_wait() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("config")).unwrap();
    let skills = Skills::open(&dir.path().join("config"), &dir.path().join("vfs")).unwrap();
    let vfs = Vfs::new(
        dir.path().join("vfs"),
        common::granted_broker(&[]),
        WatchBackend::Native,
    );
    let f = skills.propose_host_fn(vfs);
    let call = |name: String| {
        let f = f.clone();
        async move {
            let args = json!({"ext": "skills", "name": name});
            f(Message::json(args.to_string())).await
        }
    };
    for i in 0..9 {
        let name = format!("s{i}");
        let md = format!("---\nname: {name}\ndescription: D.\n---\n");
        write_files(&draft(dir.path(), &name), &[("SKILL.md", md.as_bytes())]);
    }
    for i in 0..8 {
        call(format!("s{i}")).await.unwrap();
    }
    let err = call("s8".into()).await.unwrap_err();
    assert!(err.contains("at most 8 skill proposals"), "{err}");
    // The same name again replaces its proposal.
    call("s0".into()).await.unwrap();
    let names: Vec<String> = skills.proposals().iter().map(|p| p.name.clone()).collect();
    assert_eq!(names, ["s1", "s2", "s3", "s4", "s5", "s6", "s7", "s0"]);
}

/// A diff of any length is read in full from a card that holds only its start; its spool goes with the proposal.
#[tokio::test]
async fn a_long_diff_pages_in_full_and_goes_with_the_proposal() {
    let dir = tempfile::tempdir().unwrap();
    let body: String = (0..4_000).map(|i| format!("step {i}\n")).collect();
    write_files(
        &draft(dir.path(), "trip"),
        &[
            ("SKILL.md", TRIP_MD.as_bytes()),
            ("references/steps.md", body.as_bytes()),
        ],
    );
    let server = model(&[propose("trip")]).await;
    let app = running(dir.path(), &server).await;
    let card = proposed(&app).await;
    assert_eq!(card.preview.len(), 40);
    assert!(card.diff_rows > 4_000, "{}", card.diff_rows);
    assert!(whole_diff(&app, &card.id).await.contains("+step 3999"));
    let spool = dir.path().join("cache/diffs").join(&card.diff_digest);
    assert!(spool.exists());

    within("dismiss", app.answer_skill_proposal(card.id.clone(), false))
        .await
        .unwrap();
    assert!(!spool.exists());
    assert!(within("gone", app.diff_summary(diff_of(&card.id)))
        .await
        .is_err());
}

/// A spool made again that no longer compares what the card showed is refused, and the card gets the new diff.
#[tokio::test]
async fn a_diff_of_changed_files_is_refused_and_put_on_the_card() {
    let dir = tempfile::tempdir().unwrap();
    write_files(
        &skill(dir.path(), "trip"),
        &[("SKILL.md", TRIP_MD.as_bytes())],
    );
    trip_draft(dir.path());
    let server = model(&[propose("trip")]).await;
    let app = running(dir.path(), &server).await;
    let card = proposed(&app).await;

    write_files(&skill(dir.path(), "trip"), &[("SKILL.md", b"Edited.\n")]);
    std::fs::remove_dir_all(dir.path().join("cache/diffs")).unwrap();
    let err = within("stale", app.diff_summary(diff_of(&card.id)))
        .await
        .unwrap_err();
    assert!(err.to_string().contains("was replaced"), "{err}");
    let inbox = inbox_until(&app, "the new diff", |i| {
        i.skills.iter().any(|s| s.diff_digest != card.diff_digest)
    })
    .await;
    assert_eq!(inbox.skills[0].id, card.id);
    assert!(whole_diff(&app, &card.id).await.contains("-Edited."));
}

/// A file too large to compare is counted on the card.
#[tokio::test]
async fn a_file_too_large_to_compare_is_counted() {
    let dir = tempfile::tempdir().unwrap();
    trip_draft(dir.path());
    let server = model(&[propose("trip")]).await;
    let app = running(dir.path(), &server).await;
    app.with_agent(async |a| a.extensions().debug_set_diff_memory(0))
        .await
        .unwrap();
    let card = proposed(&app).await;
    // SKILL.md is not compared for a new skill: the preview shows it.
    assert_eq!(card.diff_unreadable, 2);
}

/// A new skill of SKILL.md alone has nothing to show beside the preview, and is added all the same.
#[tokio::test]
async fn a_new_skill_of_skill_md_alone_has_an_empty_diff() {
    let dir = tempfile::tempdir().unwrap();
    write_files(
        &draft(dir.path(), "trip"),
        &[("SKILL.md", TRIP_MD.as_bytes())],
    );
    let server = model(&[propose("trip")]).await;
    let app = running(dir.path(), &server).await;
    let card = proposed(&app).await;
    assert_eq!(card.skill_md.text, TRIP_MD);
    assert_eq!(card.preview, vec![]);
    assert_eq!((card.diff_rows, card.diff_unreadable), (0, 0));
    assert_eq!(whole_diff(&app, &card.id).await, "");
    within("add", app.answer_skill_proposal(card.id, true))
        .await
        .unwrap();
    assert_eq!(
        tree(&skill(dir.path(), "trip")),
        vec![("SKILL.md".to_string(), TRIP_MD.as_bytes().to_vec())]
    );
}

async fn restart(dir: &Path, server: &ScriptedServer) -> Agent {
    within("start again", async {
        loop {
            match Agent::start(test_config(dir, &server.origin())).await {
                Err(pidroid_core::agent::AgentError::DataDirLocked) => {
                    tokio::time::sleep(Duration::from_millis(20)).await
                }
                res => return res.unwrap(),
            }
        }
    })
    .await
}

/// A staged proposal outlives a restart and is answered then; a `propose_skill` call cut off by a
/// restart ends `interrupted` and is not run again (`replay: "unsafe"`), so nothing is proposed twice.
#[tokio::test]
async fn restart_keeps_proposals_and_ends_propose_interrupted() {
    let dir = tempfile::tempdir().unwrap();
    trip_draft(dir.path());
    let server = model(&[propose("trip")]).await;
    let agent = restart(dir.path(), &server).await;
    within("submit", agent.submit("propose it", "r1", None))
        .await
        .unwrap();
    let staged = agent.skills().proposals();
    assert_eq!(staged.len(), 1);
    assert!(
        staged[0].created_ms.is_some_and(|t| t > 0),
        "the card says when it arrived"
    );
    let files = tree(&draft(dir.path(), "trip"));
    within("close", agent.close()).await.unwrap();
    // The draft is not read again.
    std::fs::remove_dir_all(draft(dir.path(), "trip")).unwrap();

    let agent = restart(dir.path(), &server).await;
    assert_eq!(listed(&agent, 1).await, staged);
    agent.skills().answer_proposal(&staged[0].id, true).unwrap();
    assert_eq!(tree(&skill(dir.path(), "trip")), files);
    within("close", agent.close()).await.unwrap();

    // Answered ones stay answered.
    let agent = restart(dir.path(), &server).await;
    assert!(agent.skills().proposals().is_empty());
    assert!(agent.skills().answer_proposal(&staged[0].id, true).is_err());
    within("close", agent.close()).await.unwrap();

    // A stored proposal whose files are not the ones its card showed is dropped.
    trip_draft(dir.path());
    let server = model(&[propose("trip")]).await;
    let agent = restart(dir.path(), &server).await;
    within("submit", agent.submit("propose it", "r2", None))
        .await
        .unwrap();
    assert_eq!(agent.skills().proposals().len(), 1);
    within("close", agent.close()).await.unwrap();
    let db = rusqlite::Connection::open(dir.path().join("policy/policy.db")).unwrap();
    assert!(
        db.execute("UPDATE skill_proposal_files SET bytes = x'00'", [])
            .unwrap()
            > 0
    );
    drop(db);
    let agent = restart(dir.path(), &server).await;
    assert!(agent.skills().proposals().is_empty());
    within("close", agent.close()).await.unwrap();

    // A call cut off while Rust reads its draft (the runtime replaced under it) is not run
    // again: it ends interrupted, and nothing is proposed.
    let dir = tempfile::tempdir().unwrap();
    trip_draft(dir.path());
    let server = model(&[propose("trip")]).await;
    let agent = restart(dir.path(), &server).await;
    let (reached, release) = agent.skills().debug_hold_propose();
    let (_, ()) = tokio::join!(
        within("submit", agent.submit("propose it", "r1", None)),
        async {
            within("the call reaches Rust", reached.notified()).await;
            within("poison", agent.debug_poison_runtime())
                .await
                .unwrap();
        }
    );
    let wake = within("resume", agent.resume()).await.unwrap();
    assert!(!wake.active, "{wake:?}");
    let results = agent_results(&agent).await;
    assert!(
        results
            .iter()
            .any(|t| t.contains("Tool propose_skill was interrupted")),
        "{results:?}"
    );
    // The held call went with its runtime: letting it go stages nothing.
    release.notify_waiters();
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(agent.skills().proposals().is_empty());
    assert!(!skill(dir.path(), "trip").exists());
    within("close", agent.close()).await.unwrap();
}

/// The card of a waiting proposal is compared again at each start, so one stored with shortened lines shows them
/// whole, against the skill as it is now.
#[tokio::test]
async fn restart_compares_a_stored_proposal_again() {
    let dir = tempfile::tempdir().unwrap();
    trip_draft(dir.path());
    let long = "word ".repeat(100);
    let md = format!("{TRIP_MD}\n{long}\n");
    write_files(&draft(dir.path(), "trip"), &[("SKILL.md", md.as_bytes())]);
    write_files(
        &skill(dir.path(), "trip"),
        &[("SKILL.md", TRIP_MD.as_bytes())],
    );
    let server = model(&[propose("trip")]).await;
    let agent = restart(dir.path(), &server).await;
    within("submit", agent.submit("propose it", "r1", None))
        .await
        .unwrap();
    let staged = agent.skills().proposals();
    assert_eq!(staged.len(), 1);
    within("close", agent.close()).await.unwrap();

    let db = rusqlite::Connection::open(dir.path().join("policy/policy.db")).unwrap();
    // As the last release stored a waiting proposal: its diff a string, and no preview.
    assert_eq!(
        db.execute(
            "UPDATE skill_proposals SET view_json = json_set(json_remove(view_json, '$.preview', '$.diff_rows', \
             '$.diff_digest', '$.diff_unreadable'), '$.diff_from_current', '+word wo', '$.diff_truncated', 0)",
            [],
        )
        .unwrap(),
        1
    );
    drop(db);

    let agent = restart(dir.path(), &server).await;
    assert_eq!(listed(&agent, 1).await, staged);
    within("close", agent.close()).await.unwrap();
}

/// A skill agent and its `propose_skill`, without a model.
fn proposer(dir: &Path) -> (Arc<Skills>, pidroid_core::runtime::HostFn) {
    std::fs::create_dir_all(dir.join("config")).unwrap();
    let skills = Skills::open(&dir.join("config"), &dir.join("vfs")).unwrap();
    let vfs = Vfs::new(
        dir.join("vfs"),
        common::granted_broker(&[]),
        WatchBackend::Native,
    );
    let f = skills.propose_host_fn(vfs);
    (skills, f)
}

async fn call_propose(f: &pidroid_core::runtime::HostFn, name: &str) -> Result<(), String> {
    let args = json!({"ext": "skills", "name": name});
    f(Message::json(args.to_string())).await.map(|_| ())
}

/// The names of the diff spools.
fn spools(dir: &Path) -> Vec<String> {
    let mut l: Vec<String> = walkdir::WalkDir::new(dir)
        .into_iter()
        .map(Result::unwrap)
        .filter(|e| e.file_type().is_file())
        .filter(|e| {
            e.path()
                .parent()
                .is_some_and(|p| p.ends_with("cache/diffs"))
        })
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    l.sort();
    l
}

const CHANGED: &str =
    "The skill on your phone changed after this card was made. The changes shown are now up to date. Look again before you update.";

/// Add writes over the installed files only if they are the ones the card compared with; otherwise the card shows the
/// diff against them, and can be answered again.
#[tokio::test]
async fn add_is_refused_when_the_installed_skill_changed() {
    let dir = tempfile::tempdir().unwrap();
    write_files(
        &skill(dir.path(), "trip"),
        &[("SKILL.md", TRIP_MD.as_bytes())],
    );
    trip_draft(dir.path());
    let server = model(&[propose("trip")]).await;
    let app = running(dir.path(), &server).await;
    let card = proposed(&app).await;

    write_files(&skill(dir.path(), "trip"), &[("SKILL.md", b"Edited.\n")]);
    let edited = tree(&skill(dir.path(), "trip"));
    let err = within("add", app.answer_skill_proposal(card.id.clone(), true))
        .await
        .unwrap_err();
    assert!(err.to_string().contains(CHANGED), "{err}");
    assert_eq!(tree(&skill(dir.path(), "trip")), edited);
    let inbox = inbox_until(&app, "the new diff", |i| {
        i.skills.iter().any(|s| s.diff_digest != card.diff_digest)
    })
    .await;
    assert_eq!(inbox.skills[0].id, card.id);
    assert!(whole_diff(&app, &card.id).await.contains("-Edited."));

    within("add again", app.answer_skill_proposal(card.id, true))
        .await
        .unwrap();
    assert_eq!(
        tree(&skill(dir.path(), "trip")),
        tree(&draft(dir.path(), "trip"))
    );
}

/// A skill that appeared under a proposal's name makes its card an update; Dismiss is never refused.
#[tokio::test]
async fn add_is_refused_when_a_skill_appeared_and_dismiss_is_not() {
    let dir = tempfile::tempdir().unwrap();
    trip_draft(dir.path());
    let server = model(&[propose("trip")]).await;
    let app = running(dir.path(), &server).await;
    let card = proposed(&app).await;
    assert!(!card.replaces);

    write_files(&skill(dir.path(), "trip"), &[("SKILL.md", b"Mine.\n")]);
    let err = within("add", app.answer_skill_proposal(card.id.clone(), true))
        .await
        .unwrap_err();
    assert!(err.to_string().contains(CHANGED), "{err}");
    let inbox = inbox_until(&app, "an update", |i| i.skills.iter().any(|s| s.replaces)).await;
    assert!(whole_diff(&app, &inbox.skills[0].id)
        .await
        .contains("-Mine."));

    write_files(
        &skill(dir.path(), "trip"),
        &[("SKILL.md", b"Mine again.\n")],
    );
    within("dismiss", app.answer_skill_proposal(card.id, false))
        .await
        .unwrap();
    assert_eq!(skills_dir(dir.path()), ["trip"]);
    inbox_until(&app, "the card gone", |i| i.skills.is_empty()).await;
}

/// What the card compared with is taken again at each start.
#[tokio::test]
async fn add_after_a_restart_is_refused_when_the_installed_skill_changed() {
    let dir = tempfile::tempdir().unwrap();
    write_files(
        &skill(dir.path(), "trip"),
        &[("SKILL.md", TRIP_MD.as_bytes())],
    );
    trip_draft(dir.path());
    let server = model(&[propose("trip")]).await;
    let agent = restart(dir.path(), &server).await;
    within("submit", agent.submit("propose it", "r1", None))
        .await
        .unwrap();
    within("close", agent.close()).await.unwrap();

    let agent = restart(dir.path(), &server).await;
    let id = listed(&agent, 1).await[0].id.clone();
    write_files(&skill(dir.path(), "trip"), &[("SKILL.md", b"Edited.\n")]);
    let err = agent.skills().answer_proposal(&id, true).unwrap_err();
    assert_eq!(err.to_string(), CHANGED);
    agent.skills().answer_proposal(&id, true).unwrap();
    within("close", agent.close()).await.unwrap();
}

/// A proposal past the limit is refused before anything is compared.
#[tokio::test]
async fn a_proposal_past_the_limit_leaves_no_spool() {
    let dir = tempfile::tempdir().unwrap();
    let (_skills, f) = proposer(dir.path());
    for i in 0..9 {
        let name = format!("s{i}");
        let md = format!("---\nname: {name}\ndescription: D.\n---\n");
        // A file of its own, so each proposal's diff has a spool of its own.
        write_files(
            &draft(dir.path(), &name),
            &[("SKILL.md", md.as_bytes()), ("n.md", name.as_bytes())],
        );
    }
    for i in 0..8 {
        call_propose(&f, &format!("s{i}")).await.unwrap();
    }
    let before = spools(dir.path());
    assert_eq!(before.len(), 8);
    call_propose(&f, "s8").await.unwrap_err();
    assert_eq!(spools(dir.path()), before);
}

/// A proposal that cannot be stored leaves no spool.
#[tokio::test]
async fn a_proposal_that_cannot_be_saved_leaves_no_spool() {
    let dir = tempfile::tempdir().unwrap();
    trip_draft(dir.path());
    let server = model(&[propose("trip")]).await;
    let app = running(dir.path(), &server).await;
    let db = rusqlite::Connection::open(dir.path().join("policy/policy.db")).unwrap();
    db.busy_timeout(Duration::from_secs(10)).unwrap();
    db.execute_batch(
        "CREATE TRIGGER no_proposals BEFORE INSERT ON skill_proposals \
         BEGIN SELECT RAISE(ABORT, 'full'); END",
    )
    .unwrap();
    within("submit", app.submit_text("propose it", vec![]))
        .await
        .unwrap();
    let results = tool_results(&app).await;
    assert!(
        results
            .last()
            .unwrap()
            .contains("could not save the proposal"),
        "{results:?}"
    );
    assert_eq!(spools(dir.path()), Vec::<String>::new());
}
