//! Installing an approved source change: the approval is consumed, the generation the card showed is
//! written, and once no turn is running the runtime restarts onto the new build, whose registry, tool views and skills
//! replace the old build's. Rolling back is the same switch. The end-to-end proof adds a tool to a built-in
//! from the phone's own source, calls it, and rolls it away again.

#![cfg(all(feature = "test-hooks", feature = "convert-child"))]

use crate::common;

use common::{
    commit_append, commit_edits, script, test_config, tool_calls_sse, tool_results, within,
    working_copy,
};

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use pidroid_core::agent::{Agent, AgentError, SubmitOutcome};
use pidroid_core::app::{App, AppConfig};
use pidroid_core::disk_space::DiskSpace;
use pidroid_core::jsbuild::history::ToCheck;
use pidroid_core::jsbuild::test_support::BaseConverter;
use pidroid_core::jsbuild::InstallError;
use pidroid_core::jsbuild::{
    list_generations, BaseManifest, Change, GenMeta, GenerationStore, Overlay,
};
use pidroid_core::runtime::{Message, SandboxError, SandboxJob, SandboxRuntime};
use pidroid_core::ui::api::types::UiDiffOf;
use pidroid_core::waker::RecordingPlatform;
use serde_json::{json, Value};
use test_support::{ScriptedServer, Step};

const HELLO: &str = include_str!("fixtures/anthropic_hello.sse");
const TOOL_WRITE: &str = include_str!("fixtures/anthropic_tool_write.sse");

/// A file of the base's `src/` that exists in every build.
const HOST: &str = "src/host.ts";
const FS_SEARCH: &str = "src/builtins/fs-search/index.ts";
const FS_SEARCH_PACKAGE: &str = "src/builtins/fs-search/package.json";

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
    // The proposals read PiDroid's repository, which the first start seeds.
    cfg.debug_skip_source_repo = false;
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

    /// Commits `tail` appended to `HOST` and proposes it (`propose_source_change`). Returns the card's id.
    async fn propose_comment(&self, tail: &str) -> String {
        commit_append(&self.dir, HOST, tail);
        let t = self.step().await;
        assert!(t.contains(": 1 changed file ("), "{t}");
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
async fn install_installs_the_shown_commit_and_restarts_when_idle() {
    let dir = tempfile::tempdir().unwrap();
    let rig = start(
        dir.path(),
        scripts(&[propose_call("add a comment")]),
        Build::Base,
    )
    .await;
    let id = rig.propose_comment("\n// shown on the card\n").await;
    // The repository changes after the card was shown: the install is of the commit the card named.
    commit_append(dir.path(), HOST, "// edited after the card\n");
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
    let mut all = scripts(&[propose_call("a comment")]);
    // Request 3: the write that parks. 4: the turn that is running when the user installs. 5: the write's answer.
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
        while rig.server.requests().len() < 4 {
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
    let mut all = scripts(&[propose_call("an echo tool")]);
    all.push(gated);
    let rig = start(dir.path(), all, Build::Real).await;
    let id = add_echo_tool(&rig).await;
    let running = {
        let agent = rig.agent.clone();
        tokio::spawn(async move { agent.submit("long", "long1", None).await })
    };
    within("the request", async {
        while rig.server.requests().len() < 3 {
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

/// A commit that adds a tool to `fs-search` (and its tool view), proposed through the model. The card's id.
async fn add_echo_tool(rig: &Rig) -> String {
    commit_edits(
        &rig.dir,
        &[
            (
                FS_SEARCH,
                "export const FsSearch = defineExtension({ name: \"fs-search\", tools: [grep, find, ls] });",
                "const echo = defineTool({\n  name: \"smoke_echo\",\n  description: \"Echoes its text.\",\n  parameters: obj({ text: str({ description: \"What to echo\" }) }),\n  replay: \"safe\",\n  execute: async args => ({ output: [{ type: \"text\", text: `echo:${args.text}` }] }),\n});\n\nexport const FsSearch = defineExtension({ name: \"fs-search\", tools: [grep, find, ls, echo] });",
            ),
            (
                FS_SEARCH_PACKAGE,
                "\"ls\": { \"displayName\": \"List folder\", \"icon\": \"search\", \"summary\": \"{args.path}\" }",
                "\"ls\": { \"displayName\": \"List folder\", \"icon\": \"search\", \"summary\": \"{args.path}\" },\n      \"smoke_echo\": { \"displayName\": \"Echo\", \"icon\": \"search\", \"summary\": \"{args.text}\" }",
            ),
        ],
        "Add an echo tool",
    );
    let t = rig.step().await;
    assert!(t.contains(": 2 changed files ("), "{t}");
    rig.agent
        .source_proposals()
        .card()
        .expect("a card")
        .id
        .clone()
}

/// End to end: an edit to the phone's own source adds a tool to a built-in; after the install the registry, the tool
/// views and the model's tool list follow the new build, a turn calls the tool, and rolling back to the original code
/// takes it away again.
#[tokio::test]
async fn overlay_adds_a_tool_to_a_builtin_end_to_end() {
    let dir = tempfile::tempdir().unwrap();
    let rig = start(
        dir.path(),
        scripts(&[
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
        scripts(&[propose_call("first"), propose_call("second")]),
        Build::Base,
    )
    .await;
    let first = rig.propose_comment("\n// one\n").await;
    rig.agent.answer_source_proposal(&first, true).unwrap();
    rig.booted(2).await;
    // The second proposal is made on the first: its commit is on top of the first one.
    commit_append(dir.path(), HOST, "// two\n");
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

/// An install records what the user approved: the commit itself for a new change, and for a change the version before
/// already records, what that record says. The changes an update dropped stay where they were.
#[tokio::test]
async fn an_install_records_the_approved_commit_of_each_change() {
    let dir = tempfile::tempdir().unwrap();
    let rig = start(
        dir.path(),
        scripts(&[propose_call("first"), propose_call("second")]),
        Build::Base,
    )
    .await;
    let first = rig.propose_comment("\n// one\n").await;
    rig.agent.answer_source_proposal(&first, true).unwrap();
    rig.booted(2).await;
    let one = active_meta(dir.path());
    assert_eq!(
        one.changes,
        [Change {
            commit: Some(one.commit.clone()),
            approved: one.commit.clone(),
        }]
    );

    // As after an update: what the version holds is not the commit the user approved.
    let approved = "a".repeat(40);
    let path = dir.path().join("js/overlay/1/meta.json");
    let mut meta = one.clone();
    meta.changes[0].approved = approved.clone();
    let dropped = |c: &str| Change {
        commit: None,
        approved: c.repeat(40),
    };
    meta.changes.insert(0, dropped("b"));
    meta.changes.push(dropped("c"));
    std::fs::write(&path, serde_json::to_vec(&meta).unwrap()).unwrap();

    commit_append(dir.path(), HOST, "// two\n");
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
    let two = active_meta(dir.path());
    assert_eq!(
        two.changes,
        [
            dropped("b"),
            Change {
                commit: Some(one.commit),
                approved,
            },
            dropped("c"),
            Change {
                commit: Some(two.commit.clone()),
                approved: two.commit,
            },
        ]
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
                base_commit: base.manifest.repo_commit.clone(),
                commit: base.manifest.repo_commit.clone(),
                interface: base.manifest.interface_version,
                created_ms: 7,
                smoke: Default::default(),
                snapshot_digest: "d".into(),
                description: "kept".into(),
                changes: Vec::new(),
            },
        )
        .unwrap()
}

/// A rollback that waits for idle ends when the agent closes: it neither keeps the data directory nor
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

/// An in-app switch never shows the first-build screen's status: the hub stays idle.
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
/// start builds it here once: the start succeeds, and the cache holds a build the runtime accepts.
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
                        base_commit: base.manifest.repo_commit.clone(),
                        commit: base.manifest.repo_commit.clone(),
                        interface: base.manifest.interface_version,
                        created_ms: 7,
                        smoke: Default::default(),
                        snapshot_digest: "d".into(),
                        description: tag.into(),
                        changes: Vec::new(),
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
        // the start and never reaches a failed boot.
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
                    base_commit: base.manifest.repo_commit.clone(),
                    commit: base.manifest.repo_commit.clone(),
                    interface: base.manifest.interface_version,
                    created_ms: 7,
                    smoke: Default::default(),
                    snapshot_digest: "d".into(),
                    description: "damaged".into(),
                    changes: Vec::new(),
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

/// Runs `git` in `dir` with no user or system configuration, fixed identities and `env`.
fn git_env(dir: &Path, args: &[&str], env: &[(&str, &Path)]) -> String {
    let mut cmd = std::process::Command::new("git");
    cmd.args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .env("GIT_AUTHOR_NAME", "Ann")
        .env("GIT_AUTHOR_EMAIL", "ann@example.com")
        .env("GIT_COMMITTER_NAME", "Ann")
        .env("GIT_COMMITTER_EMAIL", "ann@example.com");
    for (k, v) in env {
        cmd.env(k, v);
    }
    let out = cmd.output().expect("git runs");
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap().trim().to_string()
}

/// Writes a commit into the working copy of `root` whose tree is `tree_of`'s with `edits` (`(path from the
/// repository's root, new text)`, `None` deletes), with `parents`, touching no ref, index or work-tree file. Its id.
fn commit_tree(
    root: &Path,
    tree_of: &str,
    parents: &[&str],
    edits: &[(&str, Option<&str>)],
    message: &str,
) -> String {
    let work = working_copy(root);
    let scratch = tempfile::tempdir().unwrap();
    let index = scratch.path().join("index");
    let env = [("GIT_INDEX_FILE", index.as_path())];
    git_env(&work, &["read-tree", tree_of], &env);
    for (path, text) in edits {
        match text {
            Some(text) => {
                let file = scratch.path().join("blob");
                std::fs::write(&file, text).unwrap();
                let blob = git_env(&work, &["hash-object", "-w", &file.to_string_lossy()], &[]);
                git_env(
                    &work,
                    &[
                        "update-index",
                        "--add",
                        "--cacheinfo",
                        &format!("100644,{blob},{path}"),
                    ],
                    &env,
                );
            }
            None => {
                git_env(&work, &["update-index", "--force-remove", path], &env);
            }
        }
    }
    let tree = git_env(&work, &["write-tree"], &env);
    let mut args = vec!["commit-tree", tree.as_str(), "-m", message];
    for p in parents {
        args.push("-p");
        args.push(*p);
    }
    git_env(&work, &args, &[])
}

/// `runtime-js/<path>` at `rev` in the working copy of `root`.
fn show(root: &Path, rev: &str, path: &str) -> String {
    let out = std::process::Command::new("git")
        .args(["show", &format!("{rev}:{path}")])
        .current_dir(working_copy(root))
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

/// The line the older PiDroid had at the end of [`HOST`] and the installed one does not: what the update changed.
const OLD_LINE: &str = "// a line the earlier PiDroid had\n";

/// An installed generation made on an earlier PiDroid, as an APK update leaves it: in the working copy and Rust's
/// store, the earlier shipped commit (the installed one with [`OLD_LINE`] added to [`HOST`]) and the user's `commits`
/// on it (each a message and its edits, `(path from runtime-js/, new text or None)`), installed as the active
/// generation from the last one.
struct Update {
    old_base: String,
    commits: Vec<String>,
    base: BaseManifest,
}

impl Update {
    fn tip(&self) -> &str {
        self.commits.last().unwrap()
    }

    /// The ref the replay writes into the working copy.
    fn rebased_ref(&self) -> String {
        format!("refs/pidroid/rebased/{}", &self.base.repo_commit[..12])
    }
}

/// The text of `runtime-js/<path>` in the installed base.
fn base_text(dir: &Path, path: &str) -> String {
    std::fs::read_to_string(dir.join("js/base").join(path)).unwrap()
}

fn an_update(
    dir: &Path,
    commits: &[(&str, &[(&str, Option<String>)])],
    interface_delta: i64,
) -> Update {
    // The first start: the base, the store and the working copy.
    let base = pidroid_core::jsbuild::install_base(dir).unwrap().manifest;
    let shipped = base.repo_commit.clone();
    let host_now = base_text(dir, HOST);
    let host_then = format!("{host_now}{OLD_LINE}");
    let old_base = commit_tree(
        dir,
        &shipped,
        &[],
        &[(&format!("runtime-js/{HOST}"), Some(&host_then))],
        "PiDroid, an earlier version",
    );
    let mut ids: Vec<String> = Vec::new();
    let mut overlay = Overlay::default();
    for (message, edits) in commits {
        let parent = ids.last().cloned().unwrap_or_else(|| old_base.clone());
        let full: Vec<(String, Option<&str>)> = edits
            .iter()
            .map(|(p, t)| {
                let path = if p.starts_with("src/") {
                    format!("runtime-js/{p}")
                } else {
                    p.to_string()
                };
                (path, t.as_deref())
            })
            .collect();
        let refs: Vec<(&str, Option<&str>)> = full.iter().map(|(p, t)| (p.as_str(), *t)).collect();
        ids.push(commit_tree(dir, &parent, &[&parent], &refs, message));
        for (p, t) in edits.iter() {
            if !p.starts_with("src/") {
                continue;
            }
            let then = if *p == HOST {
                host_then.clone()
            } else {
                base_text(dir, p)
            };
            let base_hash = pidroid_core::jsbuild::overlay::hex_sha256(then.as_bytes());
            let entry = match t {
                Some(t) => pidroid_core::jsbuild::OverlayEntry::Edited {
                    bytes: t.as_bytes().to_vec(),
                    base_hash,
                },
                None => pidroid_core::jsbuild::OverlayEntry::Deleted { base_hash },
            };
            overlay.files.insert(p.to_string(), entry);
        }
    }
    // The proposal that installed them imported them into the store.
    let oid = |h: &str| gix::ObjectId::from_hex(h.as_bytes()).unwrap();
    let wc = pidroid_core::jsbuild::git::open_isolated(&working_copy(dir)).unwrap();
    let store = pidroid_core::jsbuild::git::open_isolated(&dir.join("js/git")).unwrap();
    pidroid_core::jsbuild::git::import(
        &wc,
        &store,
        oid(ids.last().unwrap()),
        oid(&shipped),
        Default::default(),
    )
    .unwrap();
    GenerationStore::open(dir)
        .unwrap()
        .install(
            &overlay,
            GenMeta {
                base_commit: old_base.clone(),
                commit: ids.last().unwrap().clone(),
                interface: (i64::from(base.interface_version) + interface_delta) as u32,
                created_ms: 7,
                smoke: Default::default(),
                snapshot_digest: "d".into(),
                description: "my change".into(),
                changes: Vec::new(),
            },
        )
        .unwrap();
    Update {
        old_base,
        commits: ids,
        base,
    }
}

/// `text` with `tail` appended.
fn plus(text: String, tail: &str) -> Option<String> {
    Some(format!("{text}{tail}"))
}

/// The notices of `kind` `SourceUpdate` (the update's items).
fn update_notices(agent: &Agent) -> Vec<Value> {
    agent
        .notices()
        .unwrap()
        .into_iter()
        .filter(|n| n.kind == pidroid_core::policy::NoticeKind::SourceUpdate)
        .map(|n| n.detail)
        .collect()
}

/// The working copy's `HEAD`, its branch and `git status`, which the replay must not change.
fn user_state(dir: &Path) -> (String, String, String) {
    let work = working_copy(dir);
    (
        git_env(&work, &["rev-parse", "HEAD"], &[]),
        git_env(&work, &["symbolic-ref", "HEAD"], &[]),
        git_env(&work, &["status", "--porcelain"], &[]),
    )
}

/// The generations' metadata, newest last.
fn active_meta(dir: &Path) -> GenMeta {
    let (_, _, meta) = GenerationStore::peek(dir).unwrap().active().unwrap();
    meta
}

/// A reconciliation run outside an agent start, building with the base build.
fn reconcile_env(dir: &Path) -> pidroid_core::jsbuild::ReconcileEnv {
    let (cfg, converter) = config(dir, "http://127.0.0.1:9", Build::Base);
    pidroid_core::jsbuild::ReconcileEnv {
        root: dir.to_path_buf(),
        store: Arc::new(GenerationStore::open(dir).unwrap()),
        evaluator: Arc::new(pidroid_core::jsbuild::CandidateEnv::new(
            converter,
            Arc::new(pidroid_core::jsbuild::test_support::MemoCompiler),
            cfg.sandbox.clone(),
        )),
        clock: Arc::new(pidroid_core::broker::SystemClock),
        disk: Default::default(),
    }
}

/// Two commits that do not touch what the update changed: replayed onto the new base, built, checked and installed at
/// the start, before the watchdog sees anything. The working copy gets the replayed commits under their ref, and its
/// `HEAD`, branch and work tree stay as they were. One Inbox item names the ref; the next start files nothing more.
#[tokio::test]
async fn update_with_a_clean_change_carries_it_over() {
    let dir = tempfile::tempdir().unwrap();
    pidroid_core::jsbuild::install_base(dir.path()).unwrap();
    let fs = base_text(dir.path(), FS_SEARCH);
    let u = an_update(
        dir.path(),
        &[
            (
                "Comment fs-search",
                &[(FS_SEARCH, plus(fs.clone(), "\n// mine\n"))],
            ),
            (
                "Comment it again",
                &[(FS_SEARCH, plus(fs, "\n// mine\n// and more\n"))],
            ),
        ],
        0,
    );
    let before = user_state(dir.path());
    let cfg = || config(dir.path(), "http://127.0.0.1:9", Build::Base).0;
    let agent = restart(dir.path(), cfg).await;
    assert_eq!(agent.debug_boots(), 1);
    let meta = active_meta(dir.path());
    assert_eq!(meta.base_commit, u.base.repo_commit);
    assert_ne!(meta.commit, u.tip(), "a new commit");
    assert_eq!(meta.description, "my change");
    let work = working_copy(dir.path());
    // Two replayed commits on the new base, in the working copy under their ref.
    assert_eq!(
        git_env(&work, &["rev-parse", &u.rebased_ref()], &[]),
        meta.commit
    );
    assert_eq!(
        git_env(
            &work,
            &[
                "rev-list",
                "--first-parent",
                &format!("{}..{}", u.base.repo_commit, meta.commit)
            ],
            &[]
        )
        .lines()
        .count(),
        2
    );
    git_env(
        &work,
        &[
            "merge-base",
            "--is-ancestor",
            &u.base.repo_commit,
            &meta.commit,
        ],
        &[],
    );
    assert_eq!(
        git_env(
            &work,
            &["log", "-1", "--format=%s %an %cn %ce", &meta.commit],
            &[]
        ),
        "Comment it again Ann PiDroid build@pidroid.invalid"
    );
    assert!(
        show(dir.path(), &meta.commit, &format!("runtime-js/{FS_SEARCH}"))
            .ends_with("// mine\n// and more\n")
    );
    // The update's own change stands.
    assert!(!show(dir.path(), &meta.commit, &format!("runtime-js/{HOST}")).contains(OLD_LINE));
    assert!(active_file(dir.path(), FS_SEARCH).ends_with("// mine\n// and more\n"));
    assert_eq!(
        user_state(dir.path()),
        before,
        "HEAD, the branch and the work tree are untouched"
    );
    let notices = update_notices(&agent);
    assert_eq!(
        notices,
        [json!({
            "result": "applied",
            "base": &u.base.repo_commit[..12],
            "rebased": &u.base.repo_commit[..12],
            "tip": meta.commit,
            "current": false,
        })]
    );
    assert!(agent
        .notices()
        .unwrap()
        .iter()
        .all(|n| n.kind != pidroid_core::policy::NoticeKind::SourceBootFallback));
    let list = list_generations(dir.path());
    assert_eq!(list.len(), 2);
    assert!(list
        .iter()
        .any(|g| g.meta.commit == u.tip() && g.parked.is_some()));
    within("close", agent.close()).await.unwrap();
    let agent = restart(dir.path(), cfg).await;
    assert_eq!(update_notices(&agent).len(), 1);
    assert_eq!(active_meta(dir.path()), meta);
    within("close", agent.close()).await.unwrap();
}

/// The update already has part of a commit: the carried one differs from what was approved and is counted, and
/// `App` serves that version's details. A version that is gone is refused.
#[tokio::test]
async fn an_update_that_changes_a_change_counts_it() {
    let dir = tempfile::tempdir().unwrap();
    pidroid_core::jsbuild::install_base(dir.path()).unwrap();
    let fs = base_text(dir.path(), FS_SEARCH);
    let host = base_text(dir.path(), HOST);
    an_update(
        dir.path(),
        &[(
            "Both",
            &[(HOST, Some(host)), (FS_SEARCH, plus(fs, "\n// mine\n"))],
        )],
        0,
    );
    let cfg = || config(dir.path(), "http://127.0.0.1:9", Build::Base).0;
    let agent = restart(dir.path(), cfg).await;
    let tip = active_meta(dir.path()).commit;
    let id = active(dir.path()).unwrap();
    assert_eq!(
        pidroid_core::jsbuild::history::changed_in_update(dir.path(), &tip),
        Some(ToCheck {
            version: id,
            changed: 1,
            unreadable: 0,
        })
    );
    within("close", agent.close()).await.unwrap();

    let app = App::new(AppConfig::new(cfg(), RecordingPlatform::new()));
    let id = i64::try_from(id).unwrap();
    let version = app.js_version(id).await.unwrap();
    assert_eq!(version.changes[0].moved, "changed");
    let commit = version.changes[0].commit.clone();
    let path = version.changes[0].files[0].path.clone();
    let of = |id: i64, commit: Option<String>| UiDiffOf {
        kind: "js_version".into(),
        id: id.to_string(),
        commit,
        path: Some(path.clone()),
    };
    // No agent runs.
    let summary = app.diff_summary(of(id, commit.clone())).await.unwrap();
    let digest = summary.digest.clone();
    let files = app
        .diff_files(of(id, commit.clone()), digest.clone(), 0)
        .await
        .unwrap();
    assert_eq!(files.len(), 1);
    let mut rows = Vec::new();
    for n in 0..summary.chunks {
        rows.extend(
            app.diff_chunk(of(id, commit.clone()), digest.clone(), n)
                .await
                .unwrap(),
        );
    }
    assert!(rows.iter().any(|l| l.text == "+// mine"));
    // A spool that was removed is made again.
    std::fs::remove_dir_all(dir.path().join("cache/diffs")).unwrap();
    let again = app
        .diff_chunk(of(id, commit.clone()), digest.clone(), 0)
        .await
        .unwrap();
    assert!(!again.is_empty());
    // A digest that is not this diff's is refused.
    let stale = app
        .diff_chunk(of(id, commit.clone()), "0".repeat(64), 0)
        .await
        .unwrap_err();
    assert!(stale.to_string().contains("was replaced"), "{stale}");
    for gone in [id + 7, -1] {
        for error in [
            app.js_version(gone).await.unwrap_err(),
            app.diff_summary(of(gone, None)).await.unwrap_err(),
        ] {
            assert!(
                error.to_string().contains("no longer on this phone"),
                "{error}"
            );
        }
    }
}

/// A commit that edits what the update changed: the base boots alone, the generation is set aside, and one Inbox item
/// names the commit and its file.
#[tokio::test]
async fn update_with_overlapping_change_boots_the_base_and_names_the_commit() {
    let dir = tempfile::tempdir().unwrap();
    pidroid_core::jsbuild::install_base(dir.path()).unwrap();
    let fs = base_text(dir.path(), FS_SEARCH);
    let host = base_text(dir.path(), HOST);
    let u = an_update(
        dir.path(),
        &[
            ("Comment fs-search", &[(FS_SEARCH, plus(fs, "\n// mine\n"))]),
            (
                "Reword the last line\n\nMore about it.",
                &[(HOST, plus(host, "// my version of that line\n"))],
            ),
        ],
        0,
    );
    let before = user_state(dir.path());
    let cfg = || config(dir.path(), "http://127.0.0.1:9", Build::Base).0;
    let agent = restart(dir.path(), cfg).await;
    assert_eq!(active(dir.path()), None, "the base boots");
    let notices = update_notices(&agent);
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert_eq!(notices[0]["result"], "conflict");
    assert_eq!(notices[0]["subject"], "Reword the last line");
    assert_eq!(notices[0]["files"], json!([format!("runtime-js/{HOST}")]));
    assert_eq!(notices[0]["base"], &u.base.repo_commit[..12]);
    let list = list_generations(dir.path());
    assert_eq!(list.len(), 1);
    assert!(list[0].parked.is_some());
    let work = working_copy(dir.path());
    assert!(std::process::Command::new("git")
        .args(["rev-parse", "--verify", "-q", &u.rebased_ref()])
        .current_dir(&work)
        .output()
        .unwrap()
        .stdout
        .is_empty());
    assert_eq!(user_state(dir.path()), before);
    within("close", agent.close()).await.unwrap();
    let agent = restart(dir.path(), cfg).await;
    assert_eq!(update_notices(&agent).len(), 1, "no second item");
    within("close", agent.close()).await.unwrap();
}

/// A commit the new base already has is dropped; the rest is carried over on top of the new base.
#[tokio::test]
async fn upstreamed_commit_is_dropped() {
    let dir = tempfile::tempdir().unwrap();
    pidroid_core::jsbuild::install_base(dir.path()).unwrap();
    let fs = base_text(dir.path(), FS_SEARCH);
    let host = base_text(dir.path(), HOST);
    let u = an_update(
        dir.path(),
        &[
            ("Drop the old line", &[(HOST, Some(host))]),
            ("Comment fs-search", &[(FS_SEARCH, plus(fs, "\n// mine\n"))]),
        ],
        0,
    );
    let cfg = || config(dir.path(), "http://127.0.0.1:9", Build::Base).0;
    let agent = restart(dir.path(), cfg).await;
    let meta = active_meta(dir.path());
    let work = working_copy(dir.path());
    // One commit, right on the new base.
    assert_eq!(
        git_env(&work, &["rev-parse", &format!("{}^", meta.commit)], &[]),
        u.base.repo_commit
    );
    assert_eq!(
        git_env(&work, &["log", "-1", "--format=%s", &meta.commit], &[]),
        "Comment fs-search"
    );
    let (_, overlay, _) = GenerationStore::peek(dir.path()).unwrap().active().unwrap();
    assert_eq!(overlay.files.keys().collect::<Vec<_>>(), [FS_SEARCH]);
    assert_eq!(update_notices(&agent)[0]["result"], "applied");
    within("close", agent.close()).await.unwrap();
}

/// A merge commit among the installed commits is a conflict: the base boots, and the item names the merge.
#[tokio::test]
async fn a_merge_commit_in_the_chain_counts_as_a_conflict() {
    let dir = tempfile::tempdir().unwrap();
    pidroid_core::jsbuild::install_base(dir.path()).unwrap();
    let fs = base_text(dir.path(), FS_SEARCH);
    let u = an_update(
        dir.path(),
        &[("Comment fs-search", &[(FS_SEARCH, plus(fs, "\n// mine\n"))])],
        0,
    );
    let side = commit_tree(
        dir.path(),
        &u.old_base,
        &[&u.old_base],
        &[("README.md", Some("side\n"))],
        "Side",
    );
    let merge = commit_tree(
        dir.path(),
        u.tip(),
        &[u.tip(), &side],
        &[("README.md", Some("side\n"))],
        "Merge the side branch",
    );
    let oid = |h: &str| gix::ObjectId::from_hex(h.as_bytes()).unwrap();
    pidroid_core::jsbuild::git::import(
        &pidroid_core::jsbuild::git::open_isolated(&working_copy(dir.path())).unwrap(),
        &pidroid_core::jsbuild::git::open_isolated(&dir.path().join("js/git")).unwrap(),
        oid(&merge),
        oid(&u.base.repo_commit),
        Default::default(),
    )
    .unwrap();
    let store = GenerationStore::open(dir.path()).unwrap();
    let (_, overlay, mut meta) = store.read_active().unwrap().unwrap();
    meta.commit = merge;
    store.install(&overlay, meta).unwrap();
    drop(store);
    let cfg = || config(dir.path(), "http://127.0.0.1:9", Build::Base).0;
    let agent = restart(dir.path(), cfg).await;
    assert_eq!(active(dir.path()), None);
    let notices = update_notices(&agent);
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert_eq!(notices[0]["result"], "conflict");
    assert_eq!(notices[0]["subject"], "Merge the side branch");
    assert_eq!(notices[0]["files"], json!(["README.md"]));
    within("close", agent.close()).await.unwrap();
}

/// An interface-version change: the commits are replayed, built, checked and installed as in any update.
#[tokio::test]
async fn interface_change_carries_the_edits_over() {
    let dir = tempfile::tempdir().unwrap();
    pidroid_core::jsbuild::install_base(dir.path()).unwrap();
    let fs = base_text(dir.path(), FS_SEARCH);
    let u = an_update(
        dir.path(),
        &[("Comment fs-search", &[(FS_SEARCH, plus(fs, "\n// mine\n"))])],
        -1,
    );
    let cfg = || config(dir.path(), "http://127.0.0.1:9", Build::Base).0;
    let agent = restart(dir.path(), cfg).await;
    let meta = active_meta(dir.path());
    assert_eq!(meta.base_commit, u.base.repo_commit);
    assert_eq!(meta.interface, u.base.interface_version);
    assert!(active_file(dir.path(), FS_SEARCH).ends_with("// mine\n"));
    assert_eq!(update_notices(&agent)[0]["result"], "applied");
    within("close", agent.close()).await.unwrap();
}

/// With the working copy gone, the replay still runs from the store: the generation is carried over, and nothing is
/// written where the working copy was.
#[tokio::test]
async fn replay_works_with_the_working_copy_deleted() {
    let dir = tempfile::tempdir().unwrap();
    pidroid_core::jsbuild::install_base(dir.path()).unwrap();
    let fs = base_text(dir.path(), FS_SEARCH);
    let u = an_update(
        dir.path(),
        &[("Comment fs-search", &[(FS_SEARCH, plus(fs, "\n// mine\n"))])],
        0,
    );
    std::fs::remove_dir_all(working_copy(dir.path())).unwrap();
    // `reconcile_with` installs the base, which seeds a new working copy; this start runs with none. Switched back
    // before any assertion, so the process-wide switch outlives nothing but this call.
    pidroid_core::jsbuild::repo::debug_skip(true);
    let env = reconcile_env(dir.path());
    let report = within("reconcile", pidroid_core::jsbuild::reconcile_with(&env)).await;
    pidroid_core::jsbuild::repo::debug_skip(false);
    let report = report.unwrap().unwrap();
    assert!(!working_copy(dir.path()).exists());
    let id = report.generation.expect("carried over");
    assert_eq!(active(dir.path()), Some(id));
    let meta = active_meta(dir.path());
    assert_eq!(meta.base_commit, u.base.repo_commit);
    assert_ne!(meta.commit, u.tip());
    assert!(active_file(dir.path(), FS_SEARCH).ends_with("// mine\n"));
    assert!(matches!(
        report.notice,
        Some(pidroid_core::jsbuild::UpdateNotice::Applied { .. })
    ));
}

/// A start cut off after the replay and before the new generation is active leaves the old one active; the next start
/// replays again to the same commits and installs them.
#[tokio::test]
async fn cut_off_replay_reruns() {
    let dir = tempfile::tempdir().unwrap();
    pidroid_core::jsbuild::install_base(dir.path()).unwrap();
    let fs = base_text(dir.path(), FS_SEARCH);
    let u = an_update(
        dir.path(),
        &[("Comment fs-search", &[(FS_SEARCH, plus(fs, "\n// mine\n"))])],
        0,
    );
    let old = active(dir.path());
    let env = reconcile_env(dir.path());
    env.store.fail_next_install_before_flip();
    assert!(
        within("reconcile", pidroid_core::jsbuild::reconcile_with(&env))
            .await
            .is_err()
    );
    drop(env);
    assert_eq!(active(dir.path()), old, "still the old generation");
    let work = working_copy(dir.path());
    let written = git_env(&work, &["rev-parse", &u.rebased_ref()], &[]);
    let cfg = || config(dir.path(), "http://127.0.0.1:9", Build::Base).0;
    let agent = restart(dir.path(), cfg).await;
    let meta = active_meta(dir.path());
    assert_eq!(meta.commit, written, "the same commits again");
    assert_eq!(update_notices(&agent).len(), 1);
    let list = list_generations(dir.path());
    assert_eq!(list.len(), 2, "no half-written generation is left");
    within("close", agent.close()).await.unwrap();
}

/// A commit that also changes a file outside `runtime-js/src` is carried over whole: the README change is in the
/// replayed commit, and only the JS is installed.
#[tokio::test]
async fn a_change_outside_src_rides_along() {
    let dir = tempfile::tempdir().unwrap();
    pidroid_core::jsbuild::install_base(dir.path()).unwrap();
    let fs = base_text(dir.path(), FS_SEARCH);
    let readme = show(dir.path(), "HEAD", "README.md");
    an_update(
        dir.path(),
        &[(
            "Comment fs-search and say so",
            &[
                (FS_SEARCH, plus(fs, "\n// mine\n")),
                ("README.md", plus(readme, "\nfs-search has a comment.\n")),
            ],
        )],
        0,
    );
    let cfg = || config(dir.path(), "http://127.0.0.1:9", Build::Base).0;
    let agent = restart(dir.path(), cfg).await;
    let meta = active_meta(dir.path());
    assert!(show(dir.path(), &meta.commit, "README.md").ends_with("\nfs-search has a comment.\n"));
    let (_, overlay, _) = GenerationStore::peek(dir.path()).unwrap().active().unwrap();
    assert_eq!(overlay.files.keys().collect::<Vec<_>>(), [FS_SEARCH]);
    within("close", agent.close()).await.unwrap();
}

/// A generation whose commit is not in the store (here a backup made against another build, restored with its
/// generation active): the first start cannot replay it, so the base boots, the generation is set aside and one Inbox
/// item says why. No watchdog count carried over.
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
                base_commit: "1".repeat(40),
                commit: "2".repeat(40),
                interface: base.manifest.interface_version,
                created_ms: 7,
                smoke: Default::default(),
                snapshot_digest: "d".into(),
                description: "edit from another build".into(),
                changes: Vec::new(),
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
    let notices = update_notices(&agent);
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert_eq!(notices[0]["result"], "failed");
    assert_eq!(notices[0]["files"], json!([format!("runtime-js/{HOST}")]));
    assert!(agent
        .notices()
        .unwrap()
        .iter()
        .all(|n| n.kind != pidroid_core::policy::NoticeKind::SourceBootFallback));
    assert!(!dest.join("js/overlay/reconcile-notice.json").exists());
    let list = list_generations(&dest);
    assert_eq!(list.len(), 1);
    assert!(list[0].parked.is_some());
    within("close", agent.close()).await.unwrap();
    let agent = restart(&dest, cfg).await;
    assert_eq!(update_notices(&agent).len(), 1);
    within("close", agent.close()).await.unwrap();
}

/// A backup made on an earlier PiDroid (an installed generation on an earlier shipped commit), restored on a phone
/// whose APK ships a newer commit: the backup carries Rust's store whole, so the first start replays the commits onto
/// the new base as after an update, and the change is carried over.
#[tokio::test]
async fn restore_under_a_newer_apk_replays_the_generation() {
    let tmp = tempfile::tempdir().unwrap();
    let (src, dest) = (tmp.path().join("src"), tmp.path().join("dest"));
    let fs = {
        pidroid_core::jsbuild::install_base(&src).unwrap();
        base_text(&src, FS_SEARCH)
    };
    let u = an_update(
        &src,
        &[("Comment fs-search", &[(FS_SEARCH, plus(fs, "\n// mine\n"))])],
        0,
    );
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
    // As exported: the generation is on the earlier base, and the store holds that base's objects.
    assert_eq!(active(&dest), Some(1));
    assert_eq!(active_meta(&dest).base_commit, u.old_base);

    let cfg = || config(&dest, "http://127.0.0.1:9", Build::Base).0;
    let agent = restart(&dest, cfg).await;
    assert_eq!(agent.debug_boots(), 1);
    let meta = active_meta(&dest);
    assert_eq!(meta.base_commit, u.base.repo_commit);
    assert_ne!(meta.commit, u.tip(), "a new commit");
    assert!(show(&dest, &meta.commit, &format!("runtime-js/{FS_SEARCH}")).ends_with("\n// mine\n"));
    assert!(active_file(&dest, FS_SEARCH).ends_with("\n// mine\n"));
    let notices = update_notices(&agent);
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert_eq!(notices[0]["result"], "applied");
    within("close", agent.close()).await.unwrap();
}

/// A change installed on top of the version an update made keeps that version's record, whether it runs, the original
/// code was switched on, or it was set aside.
#[tokio::test]
async fn an_install_after_an_update_keeps_the_record() {
    #[derive(Debug, Clone, Copy)]
    enum Was {
        Running,
        SwitchedOff,
        SetAside,
    }
    for was in [Was::Running, Was::SwitchedOff, Was::SetAside] {
        let dir = tempfile::tempdir().unwrap();
        pidroid_core::jsbuild::install_base(dir.path()).unwrap();
        let fs = base_text(dir.path(), FS_SEARCH);
        let host = base_text(dir.path(), HOST);
        let u = an_update(
            dir.path(),
            &[
                ("Drop the old line", &[(HOST, Some(host))]),
                ("Comment fs-search", &[(FS_SEARCH, plus(fs, "\n// mine\n"))]),
            ],
            0,
        );
        let rig = start(dir.path(), scripts(&[propose_call("more")]), Build::Base).await;
        let carried = active_meta(dir.path());
        let id = active(dir.path()).unwrap();
        let store = GenerationStore::open(dir.path()).unwrap();
        match was {
            Was::Running => {}
            Was::SwitchedOff => store.activate(None).unwrap(),
            Was::SetAside => {
                store.park(id, "it kept PiDroid from starting").unwrap();
                store.activate(None).unwrap();
            }
        }
        drop(store);
        git_env(
            &working_copy(dir.path()),
            &["reset", "-q", "--hard", &u.rebased_ref()],
            &[],
        );
        commit_append(dir.path(), HOST, "\n// two\n");
        rig.step().await;
        let card = rig
            .agent
            .source_proposals()
            .card()
            .expect("a card")
            .id
            .clone();
        rig.agent.answer_source_proposal(&card, true).unwrap();
        rig.booted(2).await;
        let meta = active_meta(dir.path());
        assert_eq!(
            meta.changes,
            [
                Change {
                    commit: None,
                    approved: u.commits[0].clone(),
                },
                Change {
                    commit: Some(carried.commit),
                    approved: u.commits[1].clone(),
                },
                Change {
                    commit: Some(meta.commit.clone()),
                    approved: meta.commit,
                },
            ],
            "{was:?}"
        );
    }
}

/// What the user approved travels with a backup: restored under another build, the carried version still names it,
/// and the store holds its commit and that commit's parent.
#[tokio::test]
async fn restore_under_a_newer_apk_keeps_the_approved_commits() {
    let tmp = tempfile::tempdir().unwrap();
    let (src, dest) = (tmp.path().join("src"), tmp.path().join("dest"));
    pidroid_core::jsbuild::install_base(&src).unwrap();
    let fs = base_text(&src, FS_SEARCH);
    let u = an_update(
        &src,
        &[("Comment fs-search", &[(FS_SEARCH, plus(fs, "\n// mine\n"))])],
        0,
    );
    // As after an earlier update: the approved commit is not one the version holds.
    let approved = commit_tree(
        &src,
        &u.old_base,
        &[&u.old_base],
        &[("README.md", Some("as approved\n"))],
        "As approved",
    );
    let oid = |h: &str| gix::ObjectId::from_hex(h.as_bytes()).unwrap();
    let open = |p: PathBuf| pidroid_core::jsbuild::git::open_isolated(&p).unwrap();
    pidroid_core::jsbuild::git::import(
        &open(working_copy(&src)),
        &open(src.join("js/git")),
        oid(&approved),
        oid(&u.base.repo_commit),
        Default::default(),
    )
    .unwrap();
    let mut meta = active_meta(&src);
    meta.changes = vec![Change {
        commit: Some(u.tip().into()),
        approved: approved.clone(),
    }];
    std::fs::write(
        src.join("js/overlay/1/meta.json"),
        serde_json::to_vec(&meta).unwrap(),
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
    let cfg = || config(&dest, "http://127.0.0.1:9", Build::Base).0;
    let agent = restart(&dest, cfg).await;
    let meta = active_meta(&dest);
    assert_eq!(meta.base_commit, u.base.repo_commit);
    assert_eq!(
        meta.changes,
        [Change {
            commit: Some(meta.commit.clone()),
            approved: approved.clone(),
        }]
    );
    let store = dest.join("js/git");
    git_env(
        &store,
        &["cat-file", "-e", &format!("{approved}^^{{tree}}")],
        &[],
    );
    assert_eq!(
        git_env(&store, &["show", &format!("{approved}:README.md")], &[]),
        "as approved"
    );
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
                base_commit: base.manifest.repo_commit.clone(),
                commit: base.manifest.repo_commit.clone(),
                interface: base.manifest.interface_version,
                created_ms: 7,
                smoke: Default::default(),
                snapshot_digest: "d".into(),
                description: description.into(),
                changes: Vec::new(),
            },
        )
        .unwrap()
}

/// The boot watchdog's end to end: the active generation fails two starts in a row, and the third boots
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

/// While storage is low, a start that fails says so and is not counted, so it never sets the edit aside; with room again
/// the same broken edit is counted and set aside as always.
#[tokio::test]
async fn a_failed_start_on_low_storage_is_not_counted() {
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
    let status = pidroid_core::jsbuild::JsStatusHub::default();
    for n in 1..=3 {
        let mut cfg = config(dir.path(), "http://127.0.0.1:9", Build::Real).0;
        cfg.disk = DiskSpace::new(|_| Ok(0));
        cfg.js_status = status.clone();
        let Err(e) = within("a start on low storage", Agent::start(cfg)).await else {
            panic!("start {n} must fail");
        };
        assert!(matches!(e, AgentError::StorageFull), "start {n}: {e:?}");
        assert_eq!(
            status.get(),
            pidroid_core::jsbuild::JsStatus::Failed {
                message: AgentError::StorageFull.to_string(),
                retryable: true,
            }
        );
    }
    assert_eq!(active(dir.path()), Some(id));
    assert_eq!(list_generations(dir.path())[0].parked, None);
    overlay_that_cannot_start_ends_on_the_base(dir.path(), id).await;
}

/// A boot that gets through on low storage still ends the run of failed starts.
#[tokio::test]
async fn a_boot_on_low_storage_clears_an_earlier_failed_start() {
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
    let store = GenerationStore::open(dir.path()).unwrap();
    pidroid_core::jsbuild::BootWatchdog::new(dir.path())
        .begin(&store, true)
        .unwrap();
    let mut cfg = config(dir.path(), "http://127.0.0.1:9", Build::Real).0;
    cfg.disk = DiskSpace::new(|_| Ok(0));
    let agent = within("start", Agent::start(cfg)).await.unwrap();
    within("close", agent.close()).await.unwrap();
    // With the count at one, one more failed start and then another would set it aside; from zero it takes both.
    let watchdog = pidroid_core::jsbuild::BootWatchdog::new(dir.path());
    for _ in 0..2 {
        assert_eq!(
            watchdog.begin(&store, true).unwrap(),
            pidroid_core::jsbuild::Begun::Overlay(id)
        );
    }
}

/// A start clears the failure an earlier one left, also when it ends before it loads any code: the failed-load screen
/// shows for as long as that status stands.
#[tokio::test]
async fn a_start_clears_the_failure_an_earlier_one_left() {
    let dir = tempfile::tempdir().unwrap();
    let status = pidroid_core::jsbuild::JsStatusHub::default();
    status.set(pidroid_core::jsbuild::JsStatus::Failed {
        message: AgentError::StorageFull.to_string(),
        retryable: true,
    });
    let mut cfg = config(dir.path(), "http://127.0.0.1:9", Build::Base).0;
    cfg.js_status = status.clone();
    cfg.origin_rewrites = vec![("https://example.com".into(), "https://example.org".into())];
    assert!(Agent::start(cfg).await.is_err());
    assert_eq!(status.get(), pidroid_core::jsbuild::JsStatus::Idle);
}

/// A version turned on while storage is low that does not start is not set aside: what ran before runs again, and it
/// can be turned on again with room.
#[tokio::test]
async fn a_failed_restart_on_low_storage_does_not_park_the_version() {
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
    GenerationStore::open(dir.path())
        .unwrap()
        .activate(None)
        .unwrap();
    let full = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let mut cfg = config(dir.path(), "http://127.0.0.1:9", Build::Real).0;
    let asked = full.clone();
    cfg.disk = DiskSpace::new(move |_| {
        Ok(if asked.load(std::sync::atomic::Ordering::SeqCst) {
            0
        } else {
            u64::MAX
        })
    });
    let agent = within("start", Agent::start(cfg)).await.unwrap();
    full.store(true, std::sync::atomic::Ordering::SeqCst);
    let err = within("turn on", agent.set_js_generation(Some(id)))
        .await
        .unwrap_err();
    assert!(err.to_string().contains("storage is full"), "{err}");
    assert_eq!(active(dir.path()), None);
    assert_eq!(list_generations(dir.path())[0].parked, None);
    // With room the same broken version is set aside after one failed restart, as always.
    full.store(false, std::sync::atomic::Ordering::SeqCst);
    within("turn on", agent.set_js_generation(Some(id)))
        .await
        .unwrap_err();
    assert!(list_generations(dir.path())[0].parked.is_some());
    within("close", agent.close()).await.unwrap();
}

/// Fills the small file system at `root`, leaving `leave` bytes free. Removing the returned file frees it.
fn fill(root: &Path, leave: u64) -> PathBuf {
    use std::io::Write;
    let at = root.join("fill");
    let _ = std::fs::remove_file(&at);
    let mut file = std::fs::File::create(&at).unwrap();
    for size in [1 << 20, 4096] {
        let block = vec![7u8; size];
        while file.write_all(&block).is_ok() {}
    }
    let len = file.metadata().unwrap().len();
    file.set_len(len.saturating_sub(leave)).unwrap();
    at
}

/// The same, on a file system that is really full. Needs a small one of its own, such as
/// `mount -t tmpfs -o size=300m tmpfs /tmp/full`, named by `PIDROID_FULL_FS_DIR`.
#[tokio::test]
#[ignore = "needs a small file system: PIDROID_FULL_FS_DIR"]
async fn a_really_full_disk_never_sets_the_edit_aside() {
    let root = PathBuf::from(std::env::var("PIDROID_FULL_FS_DIR").expect("PIDROID_FULL_FS_DIR"));
    let parked = |dir: &Path| list_generations(dir)[0].parked.clone();
    for cached in [true, false] {
        let tmp = tempfile::tempdir_in(&root).unwrap();
        let dir = tmp.path();
        let cfg = || config(dir, "http://127.0.0.1:9", Build::Real).0;
        {
            let rig = start(dir, scripts(&[propose_call("an echo tool")]), Build::Real).await;
            let id = add_echo_tool(&rig).await;
            rig.agent.answer_source_proposal(&id, true).unwrap();
            rig.booted(2).await;
            let agent = Arc::try_unwrap(rig.agent).ok().expect("one owner");
            within("close", agent.close()).await.unwrap();
        }
        let id = active(dir).unwrap();
        if !cached {
            for entry in std::fs::read_dir(dir.join("js/cache")).unwrap().flatten() {
                if entry.path().is_dir() {
                    std::fs::remove_dir_all(entry.path()).unwrap();
                }
            }
        }
        // Made with room: a config stores the test key on disk.
        let cfgs: Vec<_> = (0..3).map(|_| cfg()).collect();
        for (n, cfg) in cfgs.into_iter().enumerate() {
            let filled = fill(&root, 64 << 10);
            match within("a start on a full disk", Agent::start(cfg)).await {
                Ok(agent) => within("close", agent.close()).await.unwrap(),
                Err(e) => assert!(
                    matches!(e, AgentError::StorageFull),
                    "cached {cached}, start {n}: {e}"
                ),
            }
            std::fs::remove_file(filled).unwrap();
        }
        assert_eq!(active(dir), Some(id), "cached {cached}");
        assert_eq!(parked(dir), None, "cached {cached}");
        let agent = restart(dir, cfg).await;
        assert_eq!(active(dir), Some(id), "cached {cached}");

        // Turning the version on while full, as right after an approval: it is not set aside, and with room it can be
        // turned on again.
        within("roll back", agent.set_js_generation(None))
            .await
            .unwrap();
        let filled = fill(&root, 0);
        let turned = within("turn on", agent.set_js_generation(Some(id))).await;
        std::fs::remove_file(filled).unwrap();
        assert_eq!(turned, Err(InstallError::StorageFull), "cached {cached}");
        assert_eq!(parked(dir), None, "cached {cached}");
        within("close", agent.close()).await.unwrap();
        GenerationStore::open(dir).unwrap().activate(None).unwrap();
        let agent = restart(dir, cfg).await;
        within("turn on with room", agent.set_js_generation(Some(id)))
            .await
            .unwrap();
        assert_eq!(active(dir), Some(id), "cached {cached}");
        within("close", agent.close()).await.unwrap();
    }
}

/// A change approved while a turn runs, on a disk that is full by the time the restart comes: it is not set aside, what
/// ran before stays in use, and with room it can be turned on in Settings.
#[tokio::test]
#[ignore = "needs a small file system: PIDROID_FULL_FS_DIR"]
async fn a_really_full_disk_at_the_restart_after_approval_does_not_park() {
    let root = PathBuf::from(std::env::var("PIDROID_FULL_FS_DIR").expect("PIDROID_FULL_FS_DIR"));
    let tmp = tempfile::tempdir_in(&root).unwrap();
    let dir = tmp.path();
    let gate = Arc::new(tokio::sync::Notify::new());
    let mut gated = vec![Step::Gate(gate.clone())];
    gated.extend(script(HELLO));
    let mut all = scripts(&[propose_call("a comment"), propose_call("another")]);
    all.push(gated);
    let server = ScriptedServer::start(vec![("/v1/messages", all)]).await;
    let (cfg, converter) = config(dir, &server.origin(), Build::Real);
    let rig = Rig {
        agent: Arc::new(within("start", Agent::start(cfg)).await.unwrap()),
        dir: dir.to_path_buf(),
        server,
        converter,
        next: Default::default(),
    };
    // A version that runs before the change does, so going back means writing its number again.
    let id = rig.propose_comment("\n// first\n").await;
    rig.agent.answer_source_proposal(&id, true).unwrap();
    rig.booted(2).await;
    assert_eq!(active(dir), Some(1));
    let id = rig.propose_comment("\n// full\n").await;
    let running = {
        let agent = rig.agent.clone();
        tokio::spawn(async move { agent.submit("long", "long1", None).await })
    };
    within("the request", async {
        while rig.server.requests().len() < 5 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
    rig.agent.answer_source_proposal(&id, true).unwrap();
    within("the generation", async {
        while active(dir) != Some(2) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
    let filled = fill(&root, 0);
    gate.notify_one();
    // The turn may fail for want of room; the restart waits for it either way.
    let _ = within("the turn", running).await.unwrap();
    within("the restart and the one back", async {
        while rig.boots().await < 4 || active(dir) != Some(1) {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await;
    assert_eq!(list_generations(dir)[1].parked, None);
    std::fs::remove_file(filled).unwrap();
    // The Inbox says why, once there is room to write it.
    within("the notice", async {
        while !rig.agent.notices().is_ok_and(|n| {
            n.iter()
                .any(|n| n.detail.to_string().contains("storage is full"))
        }) {
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    })
    .await;
    within("turn on with room", rig.agent.set_js_generation(Some(2)))
        .await
        .unwrap();
    assert_eq!(active(dir), Some(2));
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

/// A built-in's runs record the build that runs as their version, so a switch to another
/// generation of PiDroid's own code (an install or a rollback) outdates them, as a new version
/// outdates an installed extension's runs (spec §5.6).
#[tokio::test]
async fn builtin_run_version_follows_the_generation() {
    let dir = tempfile::tempdir().unwrap();
    let rig = start(dir.path(), scripts(&[propose_call("first")]), Build::Base).await;
    let version = || rig.agent.debug_run_version("fs-search").unwrap().unwrap();
    let base = version();
    assert!(
        base.starts_with("builtin:") && base.len() > "builtin:".len(),
        "{base}"
    );
    let id = rig.propose_comment("\n// one\n").await;
    rig.agent.answer_source_proposal(&id, true).unwrap();
    rig.booted(2).await;
    let installed = version();
    assert_ne!(installed, base);
    within("rollback", rig.agent.set_js_generation(None))
        .await
        .unwrap();
    rig.booted(3).await;
    assert_eq!(version(), base);
}

/// Puts `rev` of the working copy into the store's and the copy's packs, as if an earlier PiDroid had shipped it, and
/// checks it out on `main`.
fn shipped_earlier(dir: &Path, rev: &str) {
    let work = working_copy(dir);
    let objects = git_env(&work, &["rev-list", "--objects", "-n1", rev], &[]);
    let list = dir.join("pack-list");
    std::fs::write(&list, objects + "\n").unwrap();
    let ids = std::fs::File::open(&list).unwrap();
    let out = std::process::Command::new("git")
        .args(["pack-objects", "-q"])
        .arg(dir.join("js/git/objects/pack/pack"))
        .current_dir(&work)
        .stdin(ids)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    git_env(&work, &["reset", "-q", "--hard", rev], &[]);
}

/// The source folder is behind because its branch holds the installed commits, which the update carries over: the
/// user gets the reconciliation's item and no second one.
#[tokio::test]
async fn the_reconcile_item_replaces_the_behind_item() {
    let dir = tempfile::tempdir().unwrap();
    pidroid_core::jsbuild::install_base(dir.path()).unwrap();
    let fs = base_text(dir.path(), FS_SEARCH);
    let u = an_update(
        dir.path(),
        &[("Comment fs-search", &[(FS_SEARCH, plus(fs, "\n// mine\n"))])],
        0,
    );
    let work = working_copy(dir.path());
    git_env(&work, &["reset", "-q", "--hard", u.tip()], &[]);
    let cfg = || config(dir.path(), "http://127.0.0.1:9", Build::Base).0;
    let agent = restart(dir.path(), cfg).await;
    let notices = update_notices(&agent);
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert_eq!(notices[0]["result"], "applied");
    // The folder holds the change on the old version, so the item says it is not on the new one there.
    assert_eq!(notices[0]["current"], false);
    assert_eq!(git_env(&work, &["rev-parse", "HEAD"], &[]), u.tip());
    within("close", agent.close()).await.unwrap();
    let agent = restart(dir.path(), cfg).await;
    assert_eq!(update_notices(&agent).len(), 1);
    within("close", agent.close()).await.unwrap();
}

/// A sandbox that cannot be started.
struct NoSandbox;

#[async_trait::async_trait]
impl SandboxRuntime for NoSandbox {
    async fn run(&self, _: SandboxJob) -> Result<Message, SandboxError> {
        Err(SandboxError::Start("no sandbox".into()))
    }
}

/// While the check of the installed edits cannot run, the folder's item waits, so the update gives one item.
#[tokio::test]
async fn the_behind_item_waits_for_a_deferred_check() {
    let dir = tempfile::tempdir().unwrap();
    pidroid_core::jsbuild::install_base(dir.path()).unwrap();
    let fs = base_text(dir.path(), FS_SEARCH);
    let u = an_update(
        dir.path(),
        &[("Comment fs-search", &[(FS_SEARCH, plus(fs, "\n// mine\n"))])],
        0,
    );
    let work = working_copy(dir.path());
    git_env(&work, &["reset", "-q", "--hard", u.tip()], &[]);
    let cfg = || {
        let mut cfg = config(dir.path(), "http://127.0.0.1:9", Build::Base).0;
        // The check of a candidate runs in the sandbox: without one it cannot run.
        cfg.sandbox = Arc::new(NoSandbox);
        cfg
    };
    let agent = restart(dir.path(), cfg).await;
    assert_eq!(update_notices(&agent), [] as [Value; 0]);
    within("close", agent.close()).await.unwrap();
    let cfg = || config(dir.path(), "http://127.0.0.1:9", Build::Base).0;
    let agent = restart(dir.path(), cfg).await;
    let notices = update_notices(&agent);
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert_eq!(notices[0]["result"], "applied");
    within("close", agent.close()).await.unwrap();
}

/// The source folder's `main` moves to the new version while the installed generation, made from commits on another
/// branch, is carried over as ever.
#[tokio::test]
async fn moving_the_branch_leaves_the_replay_alone() {
    let dir = tempfile::tempdir().unwrap();
    pidroid_core::jsbuild::install_base(dir.path()).unwrap();
    let fs = base_text(dir.path(), FS_SEARCH);
    let u = an_update(
        dir.path(),
        &[("Comment fs-search", &[(FS_SEARCH, plus(fs, "\n// mine\n"))])],
        0,
    );
    let work = working_copy(dir.path());
    git_env(&work, &["branch", "mine", u.tip()], &[]);
    shipped_earlier(dir.path(), &u.old_base);
    let cfg = || config(dir.path(), "http://127.0.0.1:9", Build::Base).0;
    let agent = restart(dir.path(), cfg).await;
    assert_eq!(
        git_env(&work, &["rev-parse", "main"], &[]),
        u.base.repo_commit
    );
    assert_eq!(git_env(&work, &["rev-parse", "mine"], &[]), u.tip());
    assert_eq!(git_env(&work, &["status", "--porcelain"], &[]), "");
    assert_eq!(active_meta(dir.path()).base_commit, u.base.repo_commit);
    let notices = update_notices(&agent);
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert_eq!(notices[0]["result"], "applied");
    // `main` is at the new version, without the changes made on `mine`.
    assert_eq!(notices[0]["current"], false);
    within("close", agent.close()).await.unwrap();
}

/// A restart that fails because storage does says nothing about the code, so the version stays turnable on.
#[tokio::test]
async fn a_restart_that_fails_on_storage_does_not_set_the_version_aside() {
    let dir = tempfile::tempdir().unwrap();
    let rig = start(dir.path(), Vec::new(), Build::Base).await;
    let id = install_empty_generation(dir.path());
    set_offline_base(dir.path());
    rig.agent.debug_fail_storage_commits_always(u32::MAX);
    let failed = within("switch", rig.agent.set_js_generation(Some(id))).await;
    assert!(failed.is_err(), "the restart failed");
    assert_eq!(list_generations(dir.path())[0].parked, None, "{failed:?}");
}

fn set_offline_base(dir: &Path) {
    GenerationStore::open(dir).unwrap().activate(None).unwrap();
}

/// Settings lists a set-aside version with no agent running, tries it again, and then shows it active.
#[tokio::test]
async fn a_set_aside_version_is_listed_retried_and_shown_active() {
    let dir = tempfile::tempdir().unwrap();
    let id = install_empty_generation(dir.path());
    let store = GenerationStore::open(dir.path()).unwrap();
    store.park(id, "it did not start: boom").unwrap();
    store.activate(None).unwrap();
    let cfg = test_config(dir.path(), "http://127.0.0.1:9");
    let app = App::new(AppConfig::new(cfg, RecordingPlatform::new()));
    let listed = app.js_generations();
    assert_eq!(listed[0].parked.as_deref(), Some("boom"));
    assert_eq!(listed[0].replaced, None);

    app.retry_js_generation(listed[0].id).await.unwrap();

    let listed = app.js_generations();
    assert!(listed[0].active);
    assert_eq!(listed[0].parked, None);
    assert!(app.retry_js_generation(99).await.is_err());
}
