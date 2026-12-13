//! Installing an approved source change (Phase 7 Task 14): the approval is consumed, the generation the card showed is
//! written, and once no turn is running the runtime restarts onto the new build, whose registry, tool views and skills
//! replace the old build's. Rolling back is the same switch. The end-to-end proof of ruling R1 adds a tool to a built-in
//! from the phone's own source, calls it, and rolls it away again.

#![cfg(all(feature = "test-hooks", feature = "convert-child"))]

mod common;

use common::{script, test_config, tool_calls_sse, tool_results, within};

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use pidroid_core::agent::{Agent, AgentError, SubmitOutcome};
use pidroid_core::app::{App, AppConfig};
use pidroid_core::jsbuild::test_support::BaseConverter;
use pidroid_core::jsbuild::{list_generations, BaseManifest, GenMeta, GenerationStore, Overlay};
use pidroid_core::waker::RecordingPlatform;
use serde_json::{json, Value};
use test_support::{ScriptedServer, Step};

const HELLO: &str = include_str!("fixtures/anthropic_hello.sse");
const TOOL_WRITE: &str = include_str!("fixtures/anthropic_tool_write.sse");

/// A file of the base's `src/` that exists in every build.
const HOST: &str = "src/host.ts";
const FS_SEARCH: &str = "src/builtins/fs-search/index.ts";
const FS_SEARCH_PACKAGE: &str = "src/builtins/fs-search/package.json";

fn draft(dir: &Path, rel: &str) -> PathBuf {
    dir.join("vfs/workspace/src-drafts").join(rel)
}

/// The draft `edit_source` made of `rel`, with `from` replaced by `to` (which must occur once).
fn edit_draft(dir: &Path, rel: &str, from: &str, to: &str) {
    let p = draft(dir, rel);
    let text = std::fs::read_to_string(&p).unwrap();
    assert_eq!(text.matches(from).count(), 1, "{rel}: {from:?}");
    std::fs::write(&p, text.replacen(from, to, 1)).unwrap();
}

fn append_draft(dir: &Path, rel: &str, tail: &str) {
    let p = draft(dir, rel);
    let mut text = std::fs::read_to_string(&p).unwrap();
    text.push_str(tail);
    std::fs::write(&p, text).unwrap();
}

/// The scripts of a model that makes one tool call per turn, in order.
fn scripts(calls: &[(&'static str, Value)]) -> Vec<Vec<Step>> {
    calls
        .iter()
        .flat_map(|c| {
            vec![
                script(&tool_calls_sse(std::slice::from_ref(c))),
                script(HELLO),
            ]
        })
        .collect()
}

fn edit_call(path: &'static str) -> (&'static str, Value) {
    ("edit_source", json!({ "path": path }))
}

fn propose_call(description: &'static str) -> (&'static str, Value) {
    (
        "propose_source_change",
        json!({ "description": description }),
    )
}

/// How the pipeline builds: `Base` answers every tree with the memoized base build (cheap, and the bytecode the
/// candidate passes is the base's); `Real` runs Rolldown in the converter child, which an edit that changes the build
/// needs.
#[derive(Clone, Copy)]
enum Build {
    Base,
    Real,
}

fn config(
    dir: &Path,
    origin: &str,
    build: Build,
) -> (pidroid_core::agent::AgentConfig, Arc<BaseConverter>) {
    let mut cfg = test_config(dir, origin);
    let counted = Arc::new(BaseConverter::new());
    cfg.debug_js_pipeline = Some((
        match build {
            Build::Base => counted.clone(),
            Build::Real => Arc::new(pidroid_core::convert::ChildRunner::beside_current_exe()),
        },
        Arc::new(pidroid_core::jsbuild::test_support::MemoCompiler),
    ));
    (cfg, counted)
}

/// A started agent over `server`'s scripts, and how many builds the counting converter was asked for.
struct Rig {
    agent: Arc<Agent>,
    dir: PathBuf,
    server: ScriptedServer,
    converter: Arc<BaseConverter>,
    next: std::sync::atomic::AtomicU32,
}

async fn start(dir: &Path, scripts: Vec<Vec<Step>>, build: Build) -> Rig {
    let server = ScriptedServer::start(vec![("/v1/messages", scripts)]).await;
    let (cfg, converter) = config(dir, &server.origin(), build);
    let agent = within("start", Agent::start(cfg)).await.unwrap();
    Rig {
        agent: Arc::new(agent),
        dir: dir.to_path_buf(),
        server,
        converter,
        next: Default::default(),
    }
}

impl Rig {
    fn request_id(&self) -> String {
        let n = self.next.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        format!("r{n}")
    }

    /// One turn: the model makes its next scripted call. The call's result.
    async fn step(&self) -> String {
        let id = self.request_id();
        within("submit", self.agent.submit("go", &id, None))
            .await
            .unwrap();
        tool_results(&self.agent)
            .await
            .pop()
            .expect("a tool result")
    }

    /// Proposes `HOST` with a comment appended: `edit_source`, the edit, `propose_source_change`. Returns the card's id.
    async fn propose_comment(&self, tail: &str) -> String {
        self.step().await;
        append_draft(&self.dir, HOST, tail);
        let t = self.step().await;
        assert!(t.starts_with("Snapshotted 1 changed file ("), "{t}");
        self.agent
            .source_proposals()
            .card()
            .expect("a card")
            .id
            .clone()
    }

    async fn boots(&self) -> u32 {
        self.agent.debug_boots()
    }

    /// Waits until the agent has booted `n` runtimes and the last one is serving.
    async fn booted(&self, n: u32) {
        within("the restart", async {
            while self.boots().await < n {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            // A call waits for the restart's write lock.
            tool_results(&self.agent).await;
        })
        .await;
        assert_eq!(self.boots().await, n);
    }
}

fn active(dir: &Path) -> Option<u64> {
    GenerationStore::peek_or_empty(dir).active_generation()
}

fn active_file(dir: &Path, path: &str) -> String {
    let (_, overlay, _) = GenerationStore::peek(dir).unwrap().active().unwrap();
    match &overlay.files[path] {
        pidroid_core::jsbuild::OverlayEntry::Edited { bytes, .. }
        | pidroid_core::jsbuild::OverlayEntry::New { bytes } => {
            String::from_utf8(bytes.clone()).unwrap()
        }
        e => panic!("{path}: {e:?}"),
    }
}

/// The agent drops: its lock is released, then another starts on the directory.
async fn restart(dir: &Path, cfg: impl Fn() -> pidroid_core::agent::AgentConfig) -> Agent {
    within("start again", async {
        loop {
            match Agent::start(cfg()).await {
                Err(AgentError::DataDirLocked) => {
                    tokio::time::sleep(Duration::from_millis(20)).await
                }
                res => return res.unwrap_or_else(|e| panic!("start {}: {e}", dir.display())),
            }
        }
    })
    .await
}

#[tokio::test]
async fn install_installs_the_shown_snapshot_and_restarts_when_idle() {
    let dir = tempfile::tempdir().unwrap();
    let rig = start(
        dir.path(),
        scripts(&[edit_call(HOST), propose_call("add a comment")]),
        Build::Base,
    )
    .await;
    let id = rig.propose_comment("\n// shown on the card\n").await;
    // The draft changes after the card was shown: the install is of the snapshot, not of the drafts.
    append_draft(dir.path(), HOST, "// edited after the card\n");
    assert_eq!(active(dir.path()), None);
    rig.agent.answer_source_proposal(&id, true).unwrap();
    rig.booted(2).await;
    assert_eq!(active(dir.path()), Some(1));
    let text = active_file(dir.path(), HOST);
    assert!(text.ends_with("// shown on the card\n"), "{text}");
    assert!(!text.contains("after the card"), "{text}");
    let gens = list_generations(dir.path());
    assert_eq!(gens.len(), 1);
    assert_eq!(gens[0].meta.description, "add a comment");
    // The approval was consumed: the next proposal can be staged.
    assert!(rig.agent.source_proposals().approved_id().is_none());
}

#[tokio::test]
async fn install_waits_for_a_running_turn_and_a_parked_task_survives_the_restart() {
    let dir = tempfile::tempdir().unwrap();
    // The gated turn: the model's answer starts only when the test says so.
    let gate = Arc::new(tokio::sync::Notify::new());
    let mut gated = vec![Step::Gate(gate.clone())];
    gated.extend(script(HELLO));
    let mut all = scripts(&[edit_call(HOST), propose_call("a comment")]);
    // Request 5: the write that parks. 6: the turn that is running when the user installs. 7: the write's answer.
    all.push(script(TOOL_WRITE));
    all.push(gated);
    all.push(script(HELLO));
    let rig = start(dir.path(), all, Build::Base).await;
    let id = rig.propose_comment("\n// idle\n").await;
    // A task Durable keeps: a write that waits on the user's approval (the turn returns parked).
    let outcome = within("submit", rig.agent.submit("write it", "w1", None))
        .await
        .unwrap();
    assert_eq!(outcome, SubmitOutcome::Parked);
    assert_eq!(rig.agent.approvals().pending().unwrap().len(), 1);
    // Next, a turn of another conversation that is still running when the user installs.
    let other = within("conversation", rig.agent.create_conversation(None))
        .await
        .unwrap();
    let running = {
        let agent = rig.agent.clone();
        tokio::spawn(async move { agent.submit("long", "long1", Some(&other)).await })
    };
    within("the request", async {
        while rig.server.requests().len() < 6 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
    rig.agent.answer_source_proposal(&id, true).unwrap();
    // The generation is written at once, and the runtime is left alone while the turn runs.
    within("the generation", async {
        while active(dir.path()).is_none() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(rig.boots().await, 1, "no restart while a turn runs");
    assert!(!running.is_finished());
    // The turn ends; then the restart.
    gate.notify_one();
    let ended = within("the turn", running).await.unwrap().unwrap();
    assert_eq!(ended, SubmitOutcome::Answered);
    rig.booted(2).await;
    // The task that waited on the user is still there, and runs once the card is answered.
    let card = rig.agent.approvals().pending().unwrap().remove(0);
    rig.agent
        .approvals()
        .answer(
            &card.id,
            pidroid_core::broker::ApprovalAnswer::Allow(pidroid_core::broker::GrantScope::Once),
        )
        .await
        .unwrap();
    let wake = within("resume", rig.agent.resume()).await.unwrap();
    assert!(!wake.active, "{wake:?}");
    assert_eq!(
        std::fs::read_to_string(dir.path().join("vfs/files/notes.md")).unwrap(),
        "hi"
    );
}

/// A crash between writing the generation and the restart: the next start boots the new generation, once, from the
/// cache the install wrote (the converter that cannot start proves nothing is built).
#[tokio::test]
async fn crash_between_generation_write_and_restart_boots_the_new_generation_once() {
    let dir = tempfile::tempdir().unwrap();
    let gate = Arc::new(tokio::sync::Notify::new());
    let mut gated = vec![Step::Gate(gate.clone())];
    gated.extend(script(HELLO));
    let mut all = scripts(&[
        edit_call(FS_SEARCH),
        edit_call(FS_SEARCH_PACKAGE),
        propose_call("an echo tool"),
    ]);
    all.push(gated);
    let rig = start(dir.path(), all, Build::Real).await;
    let id = add_echo_tool(&rig).await;
    let running = {
        let agent = rig.agent.clone();
        tokio::spawn(async move { agent.submit("long", "long1", None).await })
    };
    within("the request", async {
        while rig.server.requests().len() < 7 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
    rig.agent.answer_source_proposal(&id, true).unwrap();
    within("the generation", async {
        while active(dir.path()).is_none() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
    assert_eq!(rig.boots().await, 1);
    // The process dies here.
    running.abort();
    let _ = running.await;
    let Rig { agent, server, .. } = rig;
    drop(agent);
    // The next start: the change boots, from the cache, with the build the card's smoke tests ran.
    let (origin, d) = (server.origin(), dir.path().to_path_buf());
    let cfg = move || {
        let mut cfg = test_config(&d, &origin);
        cfg.debug_js_pipeline = Some((
            Arc::new(pidroid_core::convert::ChildRunner::new(
                "/nonexistent/pidroid-convert",
            )),
            Arc::new(pidroid_core::jsbuild::test_support::MemoCompiler),
        ));
        cfg
    };
    let agent = restart(dir.path(), cfg).await;
    assert_eq!(agent.debug_boots(), 1);
    assert_eq!(active(dir.path()), Some(1));
    assert_eq!(list_generations(dir.path()).len(), 1);
    assert!(
        pidroid_core::jsbuild::derived::current().builtins["fs-search"]
            .contains(&"smoke_echo".to_string())
    );
    within("close", agent.close()).await.unwrap();
}

/// `edit_source` and `propose_source_change` for a new tool on `fs-search` (and its tool view), through the model.
/// The card's id.
async fn add_echo_tool(rig: &Rig) -> String {
    rig.step().await;
    edit_draft(
        &rig.dir,
        FS_SEARCH,
        "export const FsSearch = defineExtension({ name: \"fs-search\", tools: [grep, find, ls] });",
        "const echo = defineTool({\n  name: \"smoke_echo\",\n  description: \"Echoes its text.\",\n  parameters: obj({ text: str({ description: \"What to echo\" }) }),\n  replay: \"safe\",\n  execute: async args => ({ output: [{ type: \"text\", text: `echo:${args.text}` }] }),\n});\n\nexport const FsSearch = defineExtension({ name: \"fs-search\", tools: [grep, find, ls, echo] });",
    );
    rig.step().await;
    edit_draft(
        &rig.dir,
        FS_SEARCH_PACKAGE,
        "\"ls\": { \"displayName\": \"List folder\", \"icon\": \"search\", \"summary\": \"{args.path}\" }",
        "\"ls\": { \"displayName\": \"List folder\", \"icon\": \"search\", \"summary\": \"{args.path}\" },\n      \"smoke_echo\": { \"displayName\": \"Echo\", \"icon\": \"search\", \"summary\": \"{args.text}\" }",
    );
    let t = rig.step().await;
    assert!(t.starts_with("Snapshotted 2 changed files ("), "{t}");
    rig.agent
        .source_proposals()
        .card()
        .expect("a card")
        .id
        .clone()
}

/// R1 end to end: an edit to the phone's own source adds a tool to a built-in; after the install the registry, the tool
/// views and the model's tool list follow the new build, a turn calls the tool, and rolling back to the original code
/// takes it away again.
#[tokio::test]
async fn overlay_adds_a_tool_to_a_builtin_end_to_end() {
    let dir = tempfile::tempdir().unwrap();
    let rig = start(
        dir.path(),
        scripts(&[
            edit_call(FS_SEARCH),
            edit_call(FS_SEARCH_PACKAGE),
            propose_call("an echo tool"),
            ("smoke_echo", json!({ "text": "hi" })),
            ("smoke_echo", json!({ "text": "again" })),
        ]),
        Build::Real,
    )
    .await;
    let before = pidroid_core::jsbuild::derived::current();
    assert!(!before.builtins["fs-search"].contains(&"smoke_echo".to_string()));
    assert!(!tool_view_names().contains(&"smoke_echo".to_string()));

    let id = add_echo_tool(&rig).await;
    rig.agent.answer_source_proposal(&id, true).unwrap();
    rig.booted(2).await;

    // The registry, the import map's stamp and the tool views are the new build's, not the old build's kept.
    let derived = pidroid_core::jsbuild::derived::current();
    assert_eq!(
        derived.builtins["fs-search"],
        ["grep", "find", "ls", "smoke_echo"]
    );
    // What was false before the install is true now: the tool is in the registry, the tool views and (below) the model's
    // reach, where the original build has none of them.
    assert_ne!(derived.builtins, before.builtins);
    assert!(tool_view_names().contains(&"smoke_echo".to_string()));
    // A turn calls the tool and gets its result.
    let t = rig.step().await;
    assert_eq!(t, "echo:hi");

    // Back to the original code: the tool is gone again.
    within("rollback", rig.agent.set_js_generation(None))
        .await
        .unwrap();
    rig.booted(3).await;
    assert_eq!(active(dir.path()), None);
    let derived = pidroid_core::jsbuild::derived::current();
    assert_eq!(derived.builtins["fs-search"], ["grep", "find", "ls"]);
    assert!(!tool_view_names().contains(&"smoke_echo".to_string()));
    let t = rig.step().await;
    // The scripted model calls the tool again, and the runtime no longer has it.
    assert!(!t.contains("echo:"), "{t}");
    assert!(
        t.to_lowercase().contains("smoke_echo") || t.to_lowercase().contains("unknown"),
        "the call fails as a call to a tool that is gone: {t}"
    );
    // The generation is kept, and can be turned on again.
    assert_eq!(list_generations(dir.path()).len(), 1);
    within("forward", rig.agent.set_js_generation(Some(1)))
        .await
        .unwrap();
    rig.booted(4).await;
    assert!(
        pidroid_core::jsbuild::derived::current().builtins["fs-search"]
            .contains(&"smoke_echo".to_string())
    );
}

fn tool_view_names() -> Vec<String> {
    pidroid_core::a2ui::tool_views()
        .iter()
        .filter(|v| v.ext == "fs-search")
        .map(|v| v.tool.clone())
        .collect()
}

#[tokio::test]
async fn rollback_to_base_only_and_to_an_older_generation() {
    let dir = tempfile::tempdir().unwrap();
    let rig = start(
        dir.path(),
        scripts(&[
            edit_call(HOST),
            propose_call("first"),
            propose_call("second"),
        ]),
        Build::Base,
    )
    .await;
    let first = rig.propose_comment("\n// one\n").await;
    rig.agent.answer_source_proposal(&first, true).unwrap();
    rig.booted(2).await;
    // The second proposal is made on the first: the draft already holds its edit.
    append_draft(dir.path(), HOST, "// two\n");
    rig.step().await;
    let second = rig
        .agent
        .source_proposals()
        .card()
        .expect("a card")
        .id
        .clone();
    rig.agent.answer_source_proposal(&second, true).unwrap();
    rig.booted(3).await;
    assert_eq!(active(dir.path()), Some(2));
    assert!(active_file(dir.path(), HOST).ends_with("// one\n// two\n"));

    within("older", rig.agent.set_js_generation(Some(1)))
        .await
        .unwrap();
    rig.booted(4).await;
    assert_eq!(active(dir.path()), Some(1));
    assert!(active_file(dir.path(), HOST).ends_with("// one\n"));

    within("base", rig.agent.set_js_generation(None))
        .await
        .unwrap();
    rig.booted(5).await;
    assert_eq!(active(dir.path()), None);
    // Both generations are kept; a generation that is gone is refused and nothing restarts.
    assert_eq!(list_generations(dir.path()).len(), 2);
    assert!(rig.agent.set_js_generation(Some(7)).await.is_err());
    assert_eq!(rig.boots().await, 5);
    // The builds were all found in the cache: the install wrote the new ones, the base's came with the APK.
    assert_eq!(
        rig.converter
            .calls
            .load(std::sync::atomic::Ordering::SeqCst),
        2
    );
}

/// Installs a generation with no edits, as the active one.
fn install_empty_generation(dir: &Path) -> u64 {
    let base = pidroid_core::jsbuild::install_base(dir).unwrap();
    GenerationStore::open(dir)
        .unwrap()
        .install(
            &Overlay::default(),
            GenMeta {
                base_commit: base.manifest.build_commit.clone(),
                interface: base.manifest.interface_version,
                created_ms: 7,
                smoke: Default::default(),
                snapshot_digest: "d".into(),
                description: "kept".into(),
            },
        )
        .unwrap()
}

/// A rollback that waits for idle ends when the agent closes (final review I2): it neither keeps the data directory nor
/// restarts a runtime on the closed agent, and the next agent starts on the directory at once. What the user chose stays
/// chosen on disk.
#[tokio::test]
async fn a_rollback_waiting_for_idle_ends_when_the_agent_closes() {
    let dir = tempfile::tempdir().unwrap();
    let rig = start(dir.path(), vec![], Build::Base).await;
    let id = install_empty_generation(dir.path());
    assert_eq!(active(dir.path()), Some(id));
    // The agent counts as busy, so the rollback waits for idle holding only what the env owns.
    rig.agent.debug_set_busy(true);
    let env = rig.agent.install_env();
    let waiting =
        tokio::spawn(async move { pidroid_core::jsbuild::set_generation(&env, None).await });
    within("the disk change", async {
        while active(dir.path()).is_some() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(!waiting.is_finished());
    assert_eq!(rig.boots().await, 1);

    let agent = Arc::into_inner(rig.agent).expect("no other owner");
    within("close", agent.close()).await.unwrap();
    // The waiting switch ended without a restart; its choice is on disk for the next start.
    let out = within("the switch", waiting).await.unwrap();
    assert_eq!(out, Err(pidroid_core::jsbuild::InstallError::Stopped));
    assert_eq!(active(dir.path()), None);
    // The directory is free at once.
    let again = restart(dir.path(), || {
        config(dir.path(), "http://127.0.0.1:9", Build::Base).0
    })
    .await;
    assert_eq!(again.debug_boots(), 1);
    within("close", again.close()).await.unwrap();
}

/// An in-app switch never shows the first-build screen's status (final review M5): the hub stays idle.
#[tokio::test]
async fn an_in_app_switch_leaves_the_first_build_status_alone() {
    let dir = tempfile::tempdir().unwrap();
    let hub = pidroid_core::jsbuild::JsStatusHub::default();
    let server = ScriptedServer::start(vec![("/v1/messages", vec![])]).await;
    let (mut cfg, _) = config(dir.path(), &server.origin(), Build::Base);
    cfg.js_status = hub.clone();
    let agent = within("start", Agent::start(cfg)).await.unwrap();
    assert_eq!(hub.get(), pidroid_core::jsbuild::JsStatus::Idle);
    let id = install_empty_generation(dir.path());
    let mut watch = hub.watch();
    watch.mark_unchanged();
    // Forward to the generation and back: two loads.
    within("forward", agent.set_js_generation(Some(id)))
        .await
        .unwrap();
    within("back", agent.set_js_generation(None)).await.unwrap();
    assert!(!watch.has_changed().unwrap(), "{:?}", hub.get());
    assert_eq!(hub.get(), pidroid_core::jsbuild::JsStatus::Idle);
    within("close", agent.close()).await.unwrap();
}

/// A cached base build that the runtime refuses (the APK's own cache is compiled on another machine) is dropped, and the
/// start builds it here once (final review I5): the start succeeds, and the cache holds a build the runtime accepts.
#[tokio::test]
async fn a_cached_base_build_the_runtime_refuses_is_dropped_and_rebuilt() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = || config(dir.path(), "http://127.0.0.1:9", Build::Base);
    let (c, _) = cfg();
    within("first start", Agent::start(c))
        .await
        .unwrap()
        .close()
        .await
        .unwrap();
    // The one cache entry, now with bytecode no runtime can load (and an index that vouches for it).
    let cache = dir.path().join("js/cache");
    let entries: Vec<_> = std::fs::read_dir(&cache)
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().len() == 64 && e.path().is_dir())
        .collect();
    assert_eq!(entries.len(), 1, "{entries:?}");
    let entry_dir = entries[0].path();
    let garbage = b"not bytecode".to_vec();
    std::fs::write(entry_dir.join("entry.qbc"), &garbage).unwrap();
    let mut index: Value =
        serde_json::from_slice(&std::fs::read(entry_dir.join("index.json")).unwrap()).unwrap();
    index["entry_sha256"] = json!(pidroid_core::jsbuild::overlay::hex_sha256(&garbage));
    std::fs::write(
        entry_dir.join("index.json"),
        serde_json::to_vec(&index).unwrap(),
    )
    .unwrap();

    let (c, converter) = cfg();
    let agent = within("second start", Agent::start(c)).await.unwrap();
    // Two runtimes were tried; the second ran a build made here, once.
    assert_eq!(agent.debug_boots(), 2);
    assert_eq!(converter.calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert_ne!(std::fs::read(entry_dir.join("entry.qbc")).unwrap(), garbage);
    within("close", agent.close()).await.unwrap();
}

/// Settings reaches the rollback with no agent running (a boot that failed, a paused app): only the disk changes.
#[tokio::test]
async fn rollback_is_reachable_with_the_agent_down() {
    let dir = tempfile::tempdir().unwrap();
    let base = pidroid_core::jsbuild::install_base(dir.path()).unwrap();
    {
        let store = GenerationStore::open(dir.path()).unwrap();
        for tag in ["one", "two"] {
            store
                .install(
                    &Overlay::default(),
                    GenMeta {
                        base_commit: base.manifest.build_commit.clone(),
                        interface: base.manifest.interface_version,
                        created_ms: 7,
                        smoke: Default::default(),
                        snapshot_digest: "d".into(),
                        description: tag.into(),
                    },
                )
                .unwrap();
        }
    }
    let manifest: BaseManifest =
        serde_json::from_slice(&std::fs::read(dir.path().join("js/base/manifest.json")).unwrap())
            .unwrap();
    assert!(!manifest.build_commit.is_empty());
    let cfg = test_config(dir.path(), "http://127.0.0.1:9");
    let app = App::new(AppConfig::new(cfg, RecordingPlatform::new()));
    // Never started: no agent.
    let listed = app.js_generations();
    assert_eq!(
        listed
            .iter()
            .map(|g| (g.id, g.description.as_str(), g.active))
            .collect::<Vec<_>>(),
        [(1, "one", false), (2, "two", true)]
    );
    app.set_js_generation(None).await.unwrap();
    assert!(app.js_generations().iter().all(|g| !g.active));
    app.set_js_generation(Some(1)).await.unwrap();
    assert!(app.js_generations()[0].active);
    // A generation that is gone is the user's plain refusal.
    let e = app.set_js_generation(Some(9)).await.unwrap_err();
    assert!(
        matches!(&e, pidroid_core::app::AppError::Invalid(t) if t.contains("no longer on this phone")),
        "{e:?}"
    );
    assert_eq!(active(dir.path()), Some(1));
}

/// The only way back from a boot that fails on the active generation (until the boot watchdog): the start fails with
/// text that sends the user to Settings, Settings goes back to the original code with no agent running, and the next
/// start boots the base.
#[tokio::test]
async fn a_failed_boot_on_the_active_generation_recovers_by_rolling_back_to_the_base() {
    let dir = tempfile::tempdir().unwrap();
    let base = pidroid_core::jsbuild::install_base(dir.path()).unwrap();
    {
        // A generation that cannot be read (a damaged index). One that merely does not fit the base is reconciled at
        // the start (Task 16) and never reaches a failed boot.
        let mut overlay = Overlay::default();
        overlay.files.insert(
            HOST.to_string(),
            pidroid_core::jsbuild::OverlayEntry::Edited {
                bytes: b"export {};\n".to_vec(),
                base_hash: "0".repeat(64),
            },
        );
        GenerationStore::open(dir.path())
            .unwrap()
            .install(
                &overlay,
                GenMeta {
                    base_commit: base.manifest.build_commit.clone(),
                    interface: base.manifest.interface_version,
                    created_ms: 7,
                    smoke: Default::default(),
                    snapshot_digest: "d".into(),
                    description: "damaged".into(),
                },
            )
            .unwrap();
        std::fs::write(dir.path().join("js/overlay/1/index.json"), b"not json").unwrap();
    }
    let cfg = || config(dir.path(), "http://127.0.0.1:9", Build::Base).0;
    let Err(AgentError::JsBuild { message, retryable }) = within("boot", Agent::start(cfg())).await
    else {
        panic!("the boot must fail on a generation that cannot be read");
    };
    assert!(!retryable);
    assert!(
        message.contains("go back to the original code"),
        "{message}"
    );
    assert_eq!(active(dir.path()), Some(1));

    // Settings, with no agent: back to the original code.
    let app = App::new(AppConfig::new(
        test_config(dir.path(), "http://127.0.0.1:9"),
        RecordingPlatform::new(),
    ));
    app.set_js_generation(None).await.unwrap();
    assert_eq!(active(dir.path()), None);

    let agent = restart(dir.path(), cfg).await;
    assert_eq!(agent.debug_boots(), 1);
    // The generation is kept, not parked: only the original code was chosen.
    assert_eq!(list_generations(dir.path()).len(), 1);
    within("close", agent.close()).await.unwrap();
}

/// An overlay that no longer fits the installed base (what an APK update leaves): the start reconciles it before the
/// watchdog sees it. The base boots, the edit stays readable for the agent, one Inbox item says so, no boot is counted and
/// no watchdog notice is filed; the next start files nothing more.
#[tokio::test]
async fn an_overlay_that_no_longer_fits_is_parked_at_start_with_one_inbox_item() {
    let dir = tempfile::tempdir().unwrap();
    let base = pidroid_core::jsbuild::install_base(dir.path()).unwrap();
    let mut overlay = Overlay::default();
    overlay.files.insert(
        HOST.to_string(),
        pidroid_core::jsbuild::OverlayEntry::Edited {
            bytes: b"export {};\n".to_vec(),
            // The base file this edit was made against is not the installed one.
            base_hash: "0".repeat(64),
        },
    );
    GenerationStore::open(dir.path())
        .unwrap()
        .install(
            &overlay,
            GenMeta {
                base_commit: "an-older-build".into(),
                interface: base.manifest.interface_version,
                created_ms: 7,
                smoke: Default::default(),
                snapshot_digest: "d".into(),
                description: "old edit".into(),
            },
        )
        .unwrap();
    let cfg = || config(dir.path(), "http://127.0.0.1:9", Build::Base).0;
    let agent = restart(dir.path(), cfg).await;
    assert_eq!(agent.debug_boots(), 1);
    assert_eq!(active(dir.path()), None, "the base boots");
    // One folder per update, named for its build.
    let folders: Vec<_> = std::fs::read_dir(dir.path().join("vfs/workspace/src-parked"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    assert_eq!(folders.len(), 1, "{folders:?}");
    assert_eq!(
        std::fs::read(folders[0].join(HOST)).unwrap(),
        b"export {};\n"
    );
    let notices = agent.notices().unwrap();
    let parked_notices = notices
        .iter()
        .filter(|n| n.kind == pidroid_core::policy::NoticeKind::SourceEditsParked)
        .count();
    assert_eq!(parked_notices, 1, "{notices:?}");
    assert!(notices
        .iter()
        .all(|n| n.kind != pidroid_core::policy::NoticeKind::SourceBootFallback));
    assert!(!dir.path().join("js/overlay/reconcile-notice.json").exists());
    let list = list_generations(dir.path());
    assert_eq!(list.len(), 1);
    assert!(list[0].parked.is_some());
    within("close", agent.close()).await.unwrap();
    let agent = restart(dir.path(), cfg).await;
    assert_eq!(agent.notices().unwrap().len(), notices.len());
    within("close", agent.close()).await.unwrap();
}

/// Phase 7 Task 18: a backup made against another build is restored with its generation active (a restore compares
/// nothing with the base), and the first start reconciles it as after an APK update: the edit that no longer fits is
/// parked and readable, the base boots, one Inbox item says so, and no watchdog count carried over.
#[tokio::test]
async fn restore_with_a_different_base_runs_reconcile_on_first_start() {
    let tmp = tempfile::tempdir().unwrap();
    let (src, dest) = (tmp.path().join("src"), tmp.path().join("dest"));
    let base = pidroid_core::jsbuild::install_base(&src).unwrap();
    let mut overlay = Overlay::default();
    overlay.files.insert(
        HOST.to_string(),
        pidroid_core::jsbuild::OverlayEntry::Edited {
            bytes: b"export {};\n".to_vec(),
            // Made against a base file this build does not have.
            base_hash: "0".repeat(64),
        },
    );
    GenerationStore::open(&src)
        .unwrap()
        .install(
            &overlay,
            GenMeta {
                base_commit: "the-exporting-build".into(),
                interface: base.manifest.interface_version,
                created_ms: 7,
                smoke: Default::default(),
                snapshot_digest: "d".into(),
                description: "edit from another build".into(),
            },
        )
        .unwrap();
    pidroid_core::export::debug_set_work_factor(Some(10));
    let archive = tmp.path().join("backup.age");
    pidroid_core::export::export_dir(&src, &archive, "pass").unwrap();
    let digest = pidroid_core::export::inspect_archive(&archive, "pass")
        .unwrap()
        .digest;
    pidroid_core::export::restore(
        &dest,
        &archive,
        "pass",
        pidroid_core::export::RestoreConfirm::Digest(digest),
    )
    .unwrap();
    // After the restore and before any start: the generation is the active one, as exported.
    assert_eq!(active(&dest), Some(1));
    assert!(!dest.join("js/overlay/boot.json").exists());

    let cfg = || config(&dest, "http://127.0.0.1:9", Build::Base).0;
    let agent = restart(&dest, cfg).await;
    assert_eq!(agent.debug_boots(), 1);
    assert_eq!(active(&dest), None, "the base boots");
    let folders: Vec<_> = std::fs::read_dir(dest.join("vfs/workspace/src-parked"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    assert_eq!(folders.len(), 1, "{folders:?}");
    assert_eq!(
        std::fs::read(folders[0].join(HOST)).unwrap(),
        b"export {};\n"
    );
    let parked_notices = agent
        .notices()
        .unwrap()
        .iter()
        .filter(|n| n.kind == pidroid_core::policy::NoticeKind::SourceEditsParked)
        .count();
    assert_eq!(parked_notices, 1);
    let list = list_generations(&dest);
    assert_eq!(list.len(), 1);
    assert!(list[0].parked.is_some());
    within("close", agent.close()).await.unwrap();
}

/// Installs a generation (as the active one) that replaces `from` (which occurs once) with `to` in `file` of the
/// installed base.
fn install_overlay(dir: &Path, file: &str, from: &str, to: &str, description: &str) -> u64 {
    let base = pidroid_core::jsbuild::install_base(dir).unwrap();
    let original = std::fs::read(base.dir.join(file)).unwrap();
    let text = String::from_utf8(original.clone()).unwrap();
    assert_eq!(text.matches(from).count(), 1, "{file}: {from:?}");
    let mut overlay = Overlay::default();
    overlay.files.insert(
        file.to_string(),
        pidroid_core::jsbuild::OverlayEntry::Edited {
            bytes: text.replacen(from, to, 1).into_bytes(),
            base_hash: pidroid_core::jsbuild::overlay::hex_sha256(&original),
        },
    );
    GenerationStore::open(dir)
        .unwrap()
        .install(
            &overlay,
            GenMeta {
                base_commit: base.manifest.build_commit.clone(),
                interface: base.manifest.interface_version,
                created_ms: 7,
                smoke: Default::default(),
                snapshot_digest: "d".into(),
                description: description.into(),
            },
        )
        .unwrap()
}

/// The boot watchdog's end to end (Phase 7 Task 15): the active generation fails two starts in a row, and the third boots
/// the base, with the generation parked and one Inbox item.
async fn overlay_that_cannot_start_ends_on_the_base(dir: &Path, id: u64) {
    let cfg = || {
        let mut cfg = config(dir, "http://127.0.0.1:9", Build::Real).0;
        cfg.debug_boot_timeout = Some(Duration::from_secs(5));
        cfg
    };
    for n in 1..=2 {
        let started = within("a start that cannot finish", Agent::start(cfg())).await;
        assert!(started.is_err(), "start {n} must fail on this code");
        // Counted before the boot began, and nothing is set aside yet.
        assert_eq!(active(dir), Some(id), "start {n}");
        assert_eq!(list_generations(dir)[0].parked, None, "start {n}");
    }
    let agent = restart(dir, cfg).await;
    assert_eq!(active(dir), None);
    let list = list_generations(dir);
    assert_eq!(list.len(), 1);
    let parked = list[0].parked.clone().expect("parked");
    assert!(parked.contains("kept PiDroid from starting"), "{parked}");
    let notices = agent.notices().unwrap();
    let fallback: Vec<_> = notices
        .iter()
        .filter(|n| n.kind == pidroid_core::policy::NoticeKind::SourceBootFallback)
        .collect();
    assert_eq!(fallback.len(), 1, "{notices:?}");
    assert_eq!(fallback[0].detail, json!({ "generation": id }));
    // The parked generation cannot be turned on again.
    assert!(matches!(
        pidroid_core::jsbuild::set_generation_offline(dir, Some(id)),
        Err(pidroid_core::jsbuild::InstallError::Parked)
    ));
    within("close", agent.close()).await.unwrap();
    // The next start is the base's, with no second notice.
    let agent = restart(dir, cfg).await;
    assert_eq!(agent.notices().unwrap().len(), notices.len());
    within("close", agent.close()).await.unwrap();
}

/// An overlay whose entry loops forever at load: the build's own description of itself spends the CPU budget, which is
/// the code's fault (not "try again"), so each start counts.
#[tokio::test]
async fn looping_module_overlay_ends_on_the_base_with_an_inbox_item() {
    let dir = tempfile::tempdir().unwrap();
    let source = std::fs::read_to_string(
        pidroid_core::jsbuild::install_base(dir.path())
            .unwrap()
            .dir
            .join(HOST),
    )
    .unwrap();
    let id = install_overlay(
        dir.path(),
        HOST,
        &source,
        &format!("{source}\nfor (;;) {{}}\n"),
        "loops at load",
    );
    overlay_that_cannot_start_ends_on_the_base(dir.path(), id).await;
}

/// An overlay that builds and describes itself but whose `boot` never returns: the start ends at the boot timeout.
#[tokio::test]
async fn overlay_whose_boot_never_returns_ends_on_the_base_with_an_inbox_item() {
    let dir = tempfile::tempdir().unwrap();
    let head = "export async function boot(cfg: BootConfig): Promise<string | null> {";
    let id = install_overlay(
        dir.path(),
        "src/harness-adapter.ts",
        head,
        &format!("{head}\n  for (;;) {{}}"),
        "boot never returns",
    );
    overlay_that_cannot_start_ends_on_the_base(dir.path(), id).await;
}

/// A start that fails because the build could not be made (a converter that does not answer) is not the code's fault: it
/// does not count, however many times it happens, and the generation stays.
#[tokio::test]
async fn retryable_build_failures_do_not_count_toward_parking() {
    let dir = tempfile::tempdir().unwrap();
    let source = std::fs::read_to_string(
        pidroid_core::jsbuild::install_base(dir.path())
            .unwrap()
            .dir
            .join(HOST),
    )
    .unwrap();
    let id = install_overlay(
        dir.path(),
        HOST,
        &source,
        &format!("{source}\n// harmless\n"),
        "a comment",
    );
    let converter = Arc::new(BaseConverter::failing_first(3));
    let cfg = || {
        let mut cfg = test_config(dir.path(), "http://127.0.0.1:9");
        cfg.debug_js_pipeline = Some((
            converter.clone(),
            Arc::new(pidroid_core::jsbuild::test_support::MemoCompiler),
        ));
        cfg
    };
    for n in 1..=3 {
        let Err(AgentError::JsBuild { retryable, .. }) =
            within("a start that cannot build", Agent::start(cfg())).await
        else {
            panic!("start {n} must fail to build");
        };
        assert!(retryable, "start {n}");
    }
    assert_eq!(active(dir.path()), Some(id));
    assert_eq!(list_generations(dir.path())[0].parked, None);
    let agent = restart(dir.path(), cfg).await;
    assert_eq!(active(dir.path()), Some(id));
    assert!(agent
        .notices()
        .unwrap()
        .iter()
        .all(|n| n.kind != pidroid_core::policy::NoticeKind::SourceBootFallback));
    within("close", agent.close()).await.unwrap();
}

/// A runtime that cannot be spawned (the code never ran) is not the code's fault: two such starts do not park.
#[tokio::test]
async fn starts_that_fail_before_the_code_runs_do_not_count_toward_parking() {
    use pidroid_core::runtime::{
        AgentRuntime, HostTable, ModuleSource, RuntimeError, RuntimeFactory, RuntimeLimits,
    };
    struct NoSpawn;
    impl RuntimeFactory for NoSpawn {
        fn spawn(
            &self,
            _: RuntimeLimits,
            _: HostTable,
            _: Arc<dyn ModuleSource>,
        ) -> Result<Arc<dyn AgentRuntime>, RuntimeError> {
            Err(RuntimeError::Js("cannot start the runtime child".into()))
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let source = std::fs::read_to_string(
        pidroid_core::jsbuild::install_base(dir.path())
            .unwrap()
            .dir
            .join(HOST),
    )
    .unwrap();
    let id = install_overlay(
        dir.path(),
        HOST,
        &source,
        &format!("{source}\n// harmless\n"),
        "a comment",
    );
    let cfg = |spawns: bool| {
        let (mut cfg, _) = config(dir.path(), "http://127.0.0.1:9", Build::Base);
        if !spawns {
            cfg.runtime_factory = Arc::new(NoSpawn);
        }
        cfg
    };
    for n in 1..=3 {
        let started = within("a start that cannot spawn", Agent::start(cfg(false))).await;
        assert!(started.is_err(), "start {n}");
    }
    assert_eq!(active(dir.path()), Some(id));
    assert_eq!(list_generations(dir.path())[0].parked, None);
    let agent = restart(dir.path(), || cfg(true)).await;
    assert_eq!(active(dir.path()), Some(id));
    within("close", agent.close()).await.unwrap();
}
