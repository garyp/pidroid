//! Installed extensions that run from a build of their files and their packages: built offline from the package
//! store, checked on every load, and built again when the build is gone or out of date.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use base64::Engine as _;
use pidroid_core::agent::{Agent, AgentConfig, SubmitOutcome};
use pidroid_core::app::{App, AppConfig, AppStatus};
use pidroid_core::convert::ChildRunner;
use pidroid_core::datadir::DataDir;
use pidroid_core::export::{self, Part, RestoreConfirm};
use pidroid_core::ext::{api_stamp, ExtensionStore, ExtensionVersion, Snapshot};
use pidroid_core::jsbuild::packages::{tarball_url, REGISTRY};
use pidroid_core::jsbuild::packages::{BuildMemory, BuildOutcome};
use pidroid_core::policy::{NoticeKind, PolicyStore};
use pidroid_core::ui::{api::types::UiReview, Answer};
use pidroid_core::waker::{RecordingPlatform, WakePlan};
use serde_json::{json, Value};
use sha2::{Digest as _, Sha512};
use test_support::{MockRegistry, ScriptedServer, Served};
use tokio::sync::Notify;

use crate::common::review::{answer, proposals, Proposal};
use crate::common::{self, script, tool_results, within, ByKind};
use crate::packages::{store_in, Tgz};

const HELLO: &str = include_str!("fixtures/anthropic_hello.sse");

/// Package `lib` 1.0.0, whose `greeting` is `greeting`.
fn lib(greeting: &str) -> Vec<u8> {
    let source = format!("export const greeting = '{greeting}';");
    Tgz::of("lib")
        .file("package/index.js", source.as_bytes())
        .build()
}

/// Extension `greeter` `version`, whose tool `greet` answers with `lib`'s greeting, locked to the tarball `lib`.
fn greeter(version: &str, lib: &[u8]) -> Snapshot {
    greeter_with(version, &[("lib", lib)])
}

/// [`greeter`], asking for each of `packages` (each 1.0.0), of which `lib` is the one it imports.
fn greeter_with(version: &str, packages: &[(&str, &[u8])]) -> Snapshot {
    let dependencies: serde_json::Map<String, Value> = packages
        .iter()
        .map(|(name, _)| (name.to_string(), json!("1.0.0")))
        .collect();
    let mut locked = serde_json::Map::new();
    locked.insert("".into(), json!({"dependencies": dependencies}));
    for (name, bytes) in packages {
        let digest = base64::engine::general_purpose::STANDARD.encode(Sha512::digest(bytes));
        locked.insert(
            format!("node_modules/{name}"),
            json!({
                "version": "1.0.0",
                "resolved": tarball_url(name, "1.0.0"),
                "integrity": format!("sha512-{digest}"),
            }),
        );
    }
    let manifest = json!({
        "name": "greeter",
        "version": version,
        "dependencies": dependencies,
        "pidroid": {"extensions": ["./index.ts"], "test": "./test.ts"},
    });
    let lock = json!({"lockfileVersion": 3, "packages": locked});
    let index = r#"import { defineExtension, defineTool } from "@earendil-works/pi-durable";
import { obj } from "@earendil-works/pi-schema";
import { greeting } from "lib";
export const E = defineExtension({
  name: "greeter",
  tools: [defineTool({ name: "greet", description: "x", parameters: obj({}),
    execute: async () => ({ output: [{ type: "text", text: greeting }] }) })],
});
"#;
    let test = r#"import { expect, test } from "vitest";
import { greeting } from "lib";
test("greets", () => expect(greeting.length > 0).toBe(true));
"#;
    files(&[
        ("package.json", manifest.to_string()),
        ("package-lock.json", lock.to_string()),
        ("index.ts", index.into()),
        ("test.ts", test.into()),
    ])
}

fn files(files: &[(&str, String)]) -> Snapshot {
    Snapshot {
        files: files
            .iter()
            .map(|(path, text)| (path.to_string(), text.clone().into_bytes()))
            .collect::<BTreeMap<_, _>>(),
    }
}

fn store(dir: &Path) -> ExtensionStore {
    let data = Arc::new(DataDir::open(dir.to_path_buf()).unwrap());
    let policy = PolicyStore::in_data_dir(data.clone()).unwrap();
    ExtensionStore::new(data, policy).unwrap()
}

/// Installs `snap` as a version with packages of its own, turned on, its tests recorded as passed.
fn install_bundled(dir: &Path, snap: &Snapshot) {
    let store = store(dir);
    let id = store.stage(snap, "{}", &api_stamp()).unwrap();
    let v = store.debug_install_bundled(&id).unwrap();
    store.set_active(&v.name, Some(&v.version)).unwrap();
}

/// A config whose converter is the desktop child, limited to `free` bytes of memory when given. `calls` is how often
/// the model calls `greet`.
async fn config(dir: &Path, calls: usize, free: Option<u64>) -> (AgentConfig, ScriptedServer) {
    let call = [
        ("message_start", json!({"type":"message_start","message":{"id":"msg_0","type":"message","role":"assistant","model":"claude-haiku-5-5","content":[],"stop_reason":null,"stop_sequence":null,"usage":{"input_tokens":10,"output_tokens":0}}})),
        ("content_block_start", json!({"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":"toolu_1","name":"greet","input":{}}})),
        ("content_block_delta", json!({"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":"{}"}})),
        ("content_block_stop", json!({"type":"content_block_stop","index":0})),
        ("message_delta", json!({"type":"message_delta","delta":{"stop_reason":"tool_use","stop_sequence":null},"usage":{"output_tokens":12}})),
        ("message_stop", json!({"type":"message_stop"})),
    ]
    .map(|(t, d): (&str, Value)| format!("event: {t}\ndata: {d}\n\n"))
    .concat();
    let scripts = (0..calls)
        .flat_map(|_| [script(&call), script(HELLO)])
        .collect();
    let model = ScriptedServer::start(vec![("/v1/messages", scripts)]).await;
    let mut cfg = common::test_config(dir, &model.origin());
    let child = ChildRunner::new(env!("CARGO_BIN_EXE_pidroid-convert"));
    cfg.converter = Arc::new(match free {
        Some(free) => child.with_free_memory(free),
        None => child,
    });
    (cfg, model)
}

/// Starts the agent and waits for the re-tests, which is where a version without a current build gets one.
async fn start(cfg: AgentConfig) -> Agent {
    let agent = within("start", Agent::start(cfg)).await.unwrap();
    within("retests", agent.debug_retests_done()).await;
    agent
}

fn version(agent: &Agent) -> ExtensionVersion {
    agent
        .extensions()
        .all_versions()
        .unwrap()
        .into_iter()
        .find(|v| v.name == "greeter")
        .expect("greeter is installed")
}

async fn greet(agent: &Agent, request: &str) -> String {
    let outcome = within("submit", agent.submit("greet", request, None))
        .await
        .unwrap();
    assert_eq!(outcome, SubmitOutcome::Answered);
    tool_results(agent).await.pop().unwrap()
}

fn build_dir(dir: &Path) -> PathBuf {
    dir.join("ext-builds/greeter/1.0.0")
}

async fn loaded(agent: &Agent) -> bool {
    agent
        .debug_extensions()
        .await
        .unwrap()
        .contains_key("greeter")
}

/// Starts with `calls` tool calls scripted, checks the tool answers "hello from lib", and closes.
async fn runs(dir: &Path) {
    let (cfg, _model) = config(dir, 1, None).await;
    let agent = start(cfg).await;
    assert_eq!(version(&agent).load_error, None);
    assert_eq!(greet(&agent, "r").await, "hello from lib");
    within("close", agent.close()).await.unwrap();
}

/// A data directory with `lib` stored and the greeter installed.
async fn installed() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let lib = lib("hello from lib");
    store_in(dir.path(), &[("lib", &lib)]).await;
    install_bundled(dir.path(), &greeter("1.0.0", &lib));
    dir
}

#[tokio::test(flavor = "multi_thread")]
async fn a_version_with_packages_is_built_and_runs_its_tool() {
    let dir = installed().await;
    assert!(!build_dir(dir.path()).exists());
    runs(dir.path()).await;
    assert!(build_dir(dir.path()).join("build.json").is_file());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_build_that_is_gone_altered_or_out_of_date_is_made_again() {
    let dir = installed().await;
    runs(dir.path()).await;
    let build = build_dir(dir.path());
    let entry = build.join("e0.mjs");
    let built = std::fs::read(&entry).unwrap();

    std::fs::write(&entry, "throw new Error('not what was built')").unwrap();
    runs(dir.path()).await;
    assert_eq!(std::fs::read(&entry).unwrap(), built);

    std::fs::remove_dir_all(&build).unwrap();
    runs(dir.path()).await;

    let meta = build.join("build.json");
    let mut json: Value = serde_json::from_slice(&std::fs::read(&meta).unwrap()).unwrap();
    let stamp = json["api_stamp"].clone();
    json["api_stamp"] = "another PiDroid".into();
    std::fs::write(&meta, json.to_string()).unwrap();
    runs(dir.path()).await;
    let json: Value = serde_json::from_slice(&std::fs::read(&meta).unwrap()).unwrap();
    assert_eq!(json["api_stamp"], stamp);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_missing_package_leaves_the_version_on_and_named() {
    let dir = installed().await;
    std::fs::remove_dir_all(dir.path().join("packages/downloaded")).unwrap();
    let (cfg, _model) = config(dir.path(), 0, None).await;
    let agent = start(cfg).await;
    let v = version(&agent);
    assert!(v.active && !loaded(&agent).await);
    let error = v.load_error.expect("a load error");
    assert!(error.contains("lib@1.0.0"), "{error}");
    within("close", agent.close()).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_build_without_memory_gives_both_numbers_and_is_tried_again() {
    let dir = installed().await;
    let (cfg, _model) = config(dir.path(), 0, Some(1_000_000)).await;
    let agent = start(cfg).await;
    let v = version(&agent);
    assert!(v.active && !loaded(&agent).await);
    let error = v.load_error.expect("a load error");
    assert!(
        error.contains("MB of memory to build, and 1 MB is free"),
        "{error}"
    );
    let refused = builds(dir.path()).remove(0);
    assert_eq!(refused.outcome, BuildOutcome::NotStarted);
    assert_eq!(refused.free_bytes, 1_000_000);
    assert!(refused.needed_bytes > refused.free_bytes && refused.set_bytes > 0);
    assert_eq!(refused.peak_bytes, None);

    // Turned on again with no more memory, it says the same and stays on.
    let e = within("activate", agent.activate("greeter", "1.0.0"))
        .await
        .unwrap_err();
    assert!(e.to_string().contains("1 MB is free"), "{e}");
    assert!(version(&agent).active);
    within("close", agent.close()).await.unwrap();

    // The next start, with memory again: a phone states what is free, and each build under that is recorded.
    let (cfg, _model) = config(dir.path(), 0, Some(2 << 30)).await;
    let agent = start(cfg).await;
    assert_eq!(version(&agent).load_error, None);
    within("close", agent.close()).await.unwrap();
    let built = builds(dir.path()).remove(0);
    assert_eq!(built.outcome, BuildOutcome::Built);
    assert_eq!(built.free_bytes, 2 << 30);
    assert!(built.peak_bytes.expect("measured") > 1_000_000);
    // A build that nothing limits is not recorded.
    let before = builds(dir.path()).len();
    std::fs::remove_dir_all(build_dir(dir.path())).unwrap();
    runs(dir.path()).await;
    assert_eq!(builds(dir.path()).len(), before);
}

fn builds(dir: &Path) -> Vec<BuildMemory> {
    pidroid_core::jsbuild::packages::recorded_builds(dir)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_version_that_no_longer_builds_is_turned_off() {
    let dir = tempfile::tempdir().unwrap();
    let lib = Tgz::of("lib")
        .file(
            "package/index.js",
            b"import 'node:net'; export const greeting = 'x';",
        )
        .build();
    store_in(dir.path(), &[("lib", &lib)]).await;
    install_bundled(dir.path(), &greeter("1.0.0", &lib));
    let (cfg, _model) = config(dir.path(), 0, None).await;
    let agent = start(cfg).await;
    let v = version(&agent);
    assert!(!v.active);
    assert!(v.load_error.unwrap().contains("node:net"));
    within("close", agent.close()).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn deleting_a_version_removes_its_build() {
    let dir = installed().await;
    runs(dir.path()).await;
    store(dir.path()).delete("greeter", None).unwrap();
    assert!(!dir.path().join("ext-builds/greeter").exists());
}

/// A version installed without this flow, with a lock it happens to hold, runs from its own files.
#[tokio::test(flavor = "multi_thread")]
async fn a_version_without_a_build_keeps_loading_from_its_files() {
    let dir = tempfile::tempdir().unwrap();
    let lib = lib("unused");
    let mut snap = greeter("1.0.0", &lib);
    let index = String::from_utf8(snap.files["index.ts"].clone())
        .unwrap()
        .replace(
            "import { greeting } from \"lib\";",
            "const greeting = \"hello from lib\";",
        );
    snap.files.insert("index.ts".into(), index.into_bytes());
    common::install(dir.path(), &[snap]);
    runs(dir.path()).await;
    assert!(!build_dir(dir.path()).exists());
}

/// The model's call of `propose_extension` for the draft `greeter`.
const PROPOSE: &str = include_str!("fixtures/anthropic_tool_propose.sse");

/// A running app over `dir` whose model proposes the draft `snap`, and a registry that serves nothing.
async fn proposing(dir: &Path, snap: &Snapshot) -> (Arc<App>, ScriptedServer, MockRegistry) {
    let draft = dir.join("vfs/workspace/ext-drafts/greeter");
    std::fs::create_dir_all(&draft).unwrap();
    for (path, bytes) in &snap.files {
        std::fs::write(draft.join(path), bytes).unwrap();
    }
    let (app, model, registry, _platform) = app_over(dir, vec![]).await;
    (app, model, registry)
}

/// The registry's answers for packages `name` 1.0.0.
fn serving(files: &[(&str, &[u8])]) -> Vec<(String, Served)> {
    files
        .iter()
        .map(|(name, bytes)| {
            (
                tarball_url(name, "1.0.0")[REGISTRY.len()..].to_string(),
                Served::Ok(bytes.to_vec()),
            )
        })
        .collect()
}

/// A running app over `dir`, whose model proposes the draft and then answers, and whose registry answers `served`.
async fn app_over(
    dir: &Path,
    served: Vec<(String, Served)>,
) -> (
    Arc<App>,
    ScriptedServer,
    MockRegistry,
    Arc<RecordingPlatform>,
) {
    app_limited_to(dir, served, None).await
}

/// [`app_over`], whose converter is limited to `free` bytes of memory when given.
async fn app_limited_to(
    dir: &Path,
    served: Vec<(String, Served)>,
    free: Option<u64>,
) -> (
    Arc<App>,
    ScriptedServer,
    MockRegistry,
    Arc<RecordingPlatform>,
) {
    let mut scripts = vec![script(PROPOSE)];
    scripts.extend((0..4).map(|_| script(HELLO)));
    let model = ScriptedServer::start(vec![("/v1/messages", scripts)]).await;
    let registry = MockRegistry::start(served).await;
    let mut cfg = common::test_config(dir, &model.origin());
    let child = ChildRunner::new(env!("CARGO_BIN_EXE_pidroid-convert"));
    cfg.converter = Arc::new(match free {
        Some(free) => child.with_free_memory(free),
        None => child,
    });
    cfg.origin_rewrites
        .push((REGISTRY.into(), registry.origin()));
    let platform = RecordingPlatform::new();
    let app = App::new(AppConfig::new(cfg, platform.clone()));
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    (app, model, registry, platform)
}

/// Proposes `snap` to an app whose registry answers `served`: the app, the card and what was served.
async fn proposed(
    dir: &Path,
    snap: &Snapshot,
    served: Vec<(String, Served)>,
) -> (
    Arc<App>,
    UiReview,
    MockRegistry,
    Arc<RecordingPlatform>,
    ScriptedServer,
) {
    let draft = dir.join("vfs/workspace/ext-drafts/greeter");
    std::fs::create_dir_all(&draft).unwrap();
    for (path, bytes) in &snap.files {
        std::fs::write(draft.join(path), bytes).unwrap();
    }
    let (app, model, registry, platform) = app_over(dir, served).await;
    within("submit", app.submit_text("propose it", vec![]))
        .await
        .unwrap();
    let card = proposals(&app, 1).await.remove(0);
    (app, card.ui, registry, platform, model)
}

/// Every version of the greeter installed, and whether it is on.
async fn versions(app: &App) -> Vec<(String, bool)> {
    app.with_agent(async |a| {
        a.extensions()
            .all_versions()
            .unwrap()
            .into_iter()
            .map(|v| (v.version, v.active))
            .collect()
    })
    .await
    .unwrap()
}

/// Nothing is left of a download or a build that did not finish.
async fn nothing_staged(dir: &Path) {
    let empty = |d: &Path| std::fs::read_dir(d).map_or(true, |mut e| e.next().is_none());
    within("nothing staged", async {
        while !(empty(&dir.join("packages/staging")) && empty(&dir.join("ext-builds/.staging"))) {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await
}

/// Allows the card `review` and returns at once.
async fn allow(app: &App, review: &UiReview) {
    let card_digest = review.card_digest.clone();
    app.answer_ask(
        &review.id,
        Answer::Review {
            accept: true,
            card_digest,
        },
    )
    .await
    .unwrap();
}

/// Waits until the registry was asked for something and the install says what it is doing.
async fn downloading(app: &App, registry: &MockRegistry, id: &str) -> (String, bool) {
    within("downloading", async {
        loop {
            match app.install_state(id) {
                Some(state) if !registry.requests().is_empty() => return state,
                _ => tokio::time::sleep(std::time::Duration::from_millis(20)).await,
            }
        }
    })
    .await
}

fn stalled(name: &str, bytes: &[u8]) -> Vec<(String, Served)> {
    let mut served = serving(&[(name, bytes)]);
    served[0].1 = Served::Stall {
        send: 10,
        body: bytes.to_vec(),
    };
    served
}

/// Proposes `snap`: the app and the card.
async fn card_of(dir: &Path, snap: &Snapshot) -> (Arc<App>, Proposal, MockRegistry) {
    let (app, _model, registry) = proposing(dir, snap).await;
    within("submit", app.submit_text("propose it", vec![]))
        .await
        .unwrap();
    let card = proposals(&app, 1).await.remove(0);
    (app, card, registry)
}

/// Proposes `snap`, which is refused: what the model was told.
async fn refusal_of(snap: &Snapshot) -> String {
    let dir = tempfile::tempdir().unwrap();
    let (app, _model, _registry) = proposing(dir.path(), snap).await;
    within("submit", app.submit_text("propose it", vec![]))
        .await
        .unwrap();
    assert!(app.watch_inbox().borrow().reviews().is_empty());
    let result = app
        .with_agent(async |a| tool_results(a).await.pop().unwrap())
        .await
        .unwrap();
    within("shutdown", app.shutdown()).await.unwrap();
    result
}

#[tokio::test(flavor = "multi_thread")]
async fn a_card_lists_the_packages_without_downloading_them() {
    let dir = tempfile::tempdir().unwrap();
    let (lib, extra) = (lib("hi"), Tgz::of("extra").build());
    let snap = greeter_with("1.0.0", &[("lib", &lib), ("extra", &extra)]);
    let (app, card, registry) = card_of(dir.path(), &snap).await;
    let packages = card.packages.as_ref().expect("a packages summary");
    assert_eq!(packages.asked, ["extra 1.0.0", "lib 1.0.0"]);
    assert_eq!(packages.to_download, 2);
    assert_eq!(packages.stored_bytes, 0);
    assert_eq!(
        card.tests,
        "run after the download, before anything is installed"
    );
    assert!(!card.ui.blocked);
    assert!(card.diff.contains("index.ts"), "{}", card.diff);
    assert!(!card.diff.contains("lockfileVersion"), "{}", card.diff);
    assert_eq!(registry.requests().len(), 0);
    let keys: Vec<_> = card.ui.sections.iter().map(|s| s.key.as_str()).collect();
    assert_eq!(keys, ["capabilities", "packages", "files"]);
    assert_eq!(card.ui.progress, None);
    assert!(!card.ui.can_stop);
    within("shutdown", app.shutdown()).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn with_every_package_stored_the_tests_run_before_the_card() {
    let dir = tempfile::tempdir().unwrap();
    let lib = lib("hi");
    store_in(dir.path(), &[("lib", &lib)]).await;
    let (app, card, _registry) = card_of(dir.path(), &greeter("1.0.0", &lib)).await;
    assert!(
        card.tests.starts_with("passed: 1 test in "),
        "{}",
        card.tests
    );
    assert_eq!(card.packages.as_ref().unwrap().to_download, 0);
    assert!(card.packages.as_ref().unwrap().stored_bytes > 0);
    within("shutdown", app.shutdown()).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn the_packages_are_compared_with_the_installed_version() {
    let dir = tempfile::tempdir().unwrap();
    let (lib, extra) = (lib("hi"), Tgz::of("extra").build());
    store_in(dir.path(), &[("lib", &lib)]).await;
    install_bundled(dir.path(), &greeter("0.9.0", &lib));
    let snap = greeter_with("1.0.0", &[("lib", &lib), ("extra", &extra)]);
    let (app, card, _registry) = card_of(dir.path(), &snap).await;
    assert_eq!(
        card.packages.as_ref().unwrap().asked,
        ["+ extra 1.0.0", "lib 1.0.0"]
    );
    within("shutdown", app.shutdown()).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn packages_an_unbundled_version_never_ran_with_are_shown_as_added() {
    let dir = tempfile::tempdir().unwrap();
    let (lib, extra) = (lib("hi"), Tgz::of("extra").build());
    store_in(dir.path(), &[("lib", &lib)]).await;
    {
        let store = store(dir.path());
        let snap = greeter("0.9.0", &lib);
        let id = store.stage(&snap, "{}", &api_stamp()).unwrap();
        let v = store.install(&id).unwrap();
        store.set_active(&v.name, Some(&v.version)).unwrap();
    }
    let snap = greeter_with("1.0.0", &[("lib", &lib), ("extra", &extra)]);
    let (app, card, _registry) = card_of(dir.path(), &snap).await;
    assert_eq!(
        card.packages.as_ref().unwrap().asked,
        ["+ extra 1.0.0", "+ lib 1.0.0"]
    );
    within("shutdown", app.shutdown()).await.unwrap();
}

/// An app over `dir`, whose greeter is on and lacks `lib`, with its re-tests done.
async fn lacking(
    dir: &Path,
    served: Vec<(String, Served)>,
) -> (Arc<App>, ScriptedServer, MockRegistry) {
    let (app, model, registry, _platform) = app_over(dir, served).await;
    app.with_agent(async |a| within("retests", a.debug_retests_done()).await)
        .await
        .unwrap();
    (app, model, registry)
}

async fn load_error(app: &App) -> Option<String> {
    app.with_agent(async |a| version(a).load_error)
        .await
        .unwrap()
}

async fn turn_on(app: &App) -> Result<(), String> {
    within(
        "turn on",
        app.set_extension_active("greeter".into(), Some("1.0.0".into())),
    )
    .await
    .map_err(|e| format!("{e:?}"))
}

#[tokio::test(flavor = "multi_thread")]
async fn turning_a_version_on_downloads_the_packages_it_lacks() {
    let dir = installed().await;
    std::fs::remove_dir_all(dir.path().join("packages/downloaded")).unwrap();
    let (app, _model, registry) = lacking(dir.path(), vec![]).await;
    let error = load_error(&app).await.expect("a load error");
    assert!(error.contains("turn it off and on while online"), "{error}");
    assert_eq!(registry.requests().len(), 0);
    let why = turn_on(&app).await.unwrap_err();
    assert!(why.contains("Could not add lib@1.0.0"), "{why}");
    within("shutdown", app.shutdown()).await.unwrap();

    let served = serving(&[("lib", &lib("hello from lib"))]);
    let (app, _model, registry) = lacking(dir.path(), served).await;
    within("off", app.set_extension_active("greeter".into(), None))
        .await
        .unwrap();
    turn_on(&app).await.unwrap();
    assert_eq!(registry.requests().len(), 1);
    assert_eq!(load_error(&app).await, None);
    let on = app.with_agent(async |a| loaded(a).await).await.unwrap();
    assert!(on);
    within("shutdown", app.shutdown()).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn turning_off_while_turning_on_downloads_leaves_it_off() {
    let dir = installed().await;
    std::fs::remove_dir_all(dir.path().join("packages/downloaded")).unwrap();
    let gate = Arc::new(Notify::new());
    let mut served = serving(&[("lib", &lib("hello from lib"))]);
    served[0].1 = Served::Held {
        gate: gate.clone(),
        body: lib("hello from lib"),
    };
    let (app, _model, registry) = lacking(dir.path(), served).await;
    let turning = tokio::spawn({
        let app = app.clone();
        async move { turn_on(&app).await }
    });
    within("downloading", async {
        while registry.requests().is_empty() {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await;
    within("off", app.set_extension_active("greeter".into(), None))
        .await
        .unwrap();
    gate.notify_one();
    within("turn on", turning).await.unwrap().unwrap();
    assert_eq!(versions(&app).await, [("1.0.0".to_string(), false)]);
    within("shutdown", app.shutdown()).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn shutting_down_ends_the_download_of_a_turn_on() {
    let dir = installed().await;
    std::fs::remove_dir_all(dir.path().join("packages/downloaded")).unwrap();
    let served = stalled("lib", &lib("hello from lib"));
    let (app, _model, registry) = lacking(dir.path(), served).await;
    let turning = tokio::spawn({
        let app = app.clone();
        async move { turn_on(&app).await }
    });
    within("downloading", async {
        while registry.requests().is_empty() {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await;
    within("shutdown", app.shutdown()).await.unwrap();
    within("turn on", turning).await.unwrap().unwrap_err();
    nothing_staged(dir.path()).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_package_store_that_cannot_open_does_not_stop_the_start() {
    let dir = installed().await;
    std::fs::remove_dir_all(dir.path().join("packages")).unwrap();
    std::fs::write(dir.path().join("packages"), b"not a folder").unwrap();
    let (cfg, _model) = config(dir.path(), 0, None).await;
    let agent = start(cfg).await;
    let v = version(&agent);
    assert!(v.active && !loaded(&agent).await);
    let error = v.load_error.expect("a load error");
    assert!(error.contains("package store"), "{error}");
    within("close", agent.close()).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failing_test_or_a_bad_lock_makes_no_card() {
    let lib = lib("hi");
    let mut missing = greeter("1.0.0", &lib);
    missing.files.remove("package-lock.json");
    let result = refusal_of(&missing).await;
    assert!(
        result.contains("`package.json` asks for packages and there is no `package-lock.json`."),
        "{result}"
    );

    let mut stale = greeter("1.0.0", &lib);
    let manifest = String::from_utf8(stale.files["package.json"].clone())
        .unwrap()
        .replace(r#""lib":"1.0.0""#, r#""lib":"2.0.0""#);
    stale
        .files
        .insert("package.json".into(), manifest.into_bytes());
    let result = refusal_of(&stale).await;
    assert!(
        result.contains("was not made from this `package.json`"),
        "{result}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failing_test_with_stored_packages_makes_no_card() {
    let dir = tempfile::tempdir().unwrap();
    let lib = lib("hi");
    store_in(dir.path(), &[("lib", &lib)]).await;
    let mut failing = greeter("1.0.0", &lib);
    failing.files.insert(
        "test.ts".into(),
        br#"import { expect, test } from "vitest";
test("greets", () => expect(1).toBe(2));
"#
        .to_vec(),
    );
    let (app, _model, _registry) = proposing(dir.path(), &failing).await;
    within("submit", app.submit_text("propose it", vec![]))
        .await
        .unwrap();
    assert!(app.watch_inbox().borrow().reviews().is_empty());
    let result = app
        .with_agent(async |a| tool_results(a).await.pop().unwrap())
        .await
        .unwrap();
    assert!(result.contains("greets"), "{result}");
    within("shutdown", app.shutdown()).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_proposal_without_memory_gives_the_assistant_both_numbers_to_pass_on() {
    let dir = tempfile::tempdir().unwrap();
    let lib = lib("hi");
    store_in(dir.path(), &[("lib", &lib)]).await;
    let draft = dir.path().join("vfs/workspace/ext-drafts/greeter");
    std::fs::create_dir_all(&draft).unwrap();
    for (path, bytes) in &greeter("1.0.0", &lib).files {
        std::fs::write(draft.join(path), bytes).unwrap();
    }
    let (app, _model, _registry, _platform) =
        app_limited_to(dir.path(), vec![], Some(1_000_000)).await;
    within("submit", app.submit_text("propose it", vec![]))
        .await
        .unwrap();
    assert!(app.watch_inbox().borrow().reviews().is_empty());
    let result = app
        .with_agent(async |a| tool_results(a).await.pop().unwrap())
        .await
        .unwrap();
    assert!(
        result.contains("Its packages need about 9 MB of memory to build, and 1 MB is free."),
        "{result}"
    );
    assert!(
        result.contains("Tell the user this, with both numbers"),
        "{result}"
    );
    within("shutdown", app.shutdown()).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn an_install_without_memory_says_what_to_do_on_the_card() {
    let dir = tempfile::tempdir().unwrap();
    let lib = lib("hi");
    let draft = dir.path().join("vfs/workspace/ext-drafts/greeter");
    std::fs::create_dir_all(&draft).unwrap();
    for (path, bytes) in &greeter("1.0.0", &lib).files {
        std::fs::write(draft.join(path), bytes).unwrap();
    }
    let served = serving(&[("lib", &lib)]);
    let (app, _model, _registry, _platform) =
        app_limited_to(dir.path(), served, Some(1_000_000)).await;
    within("submit", app.submit_text("propose it", vec![]))
        .await
        .unwrap();
    let card = proposals(&app, 1).await.remove(0);
    let why = answer(&app, &card.ui.id, true).await.unwrap_err();
    assert_eq!(
        why,
        "This can't be installed right now. Its packages need about 9 MB of memory to build, and 1 MB is free. \
         Close other apps and ask the assistant to propose it again, or ask it to use smaller packages."
    );
    assert!(versions(&app).await.is_empty());
    within("shutdown", app.shutdown()).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn allowing_downloads_builds_and_installs() {
    let dir = tempfile::tempdir().unwrap();
    let lib = lib("hello from lib");
    let served = serving(&[("lib", &lib)]);
    let (app, card, registry, platform, _model) =
        proposed(dir.path(), &greeter("1.0.0", &lib), served).await;
    assert_eq!(registry.requests().len(), 0);
    platform.plans.lock().unwrap().clear();
    answer(&app, &card.id, true).await.unwrap();
    assert_eq!(registry.requests().len(), 1);
    assert_eq!(versions(&app).await, [("1.0.0".to_string(), true)]);
    assert!(build_dir(dir.path()).join("build.json").is_file());
    within("the install ended", async {
        while app.install_state(&card.id).is_some() {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await;
    // The service ran while it installed, and stopped after.
    within("plan off", async {
        while app.last_plan() != Some(WakePlan::OFF) {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await;
    assert!(platform.plans.lock().unwrap().iter().any(|p| p.service));
    nothing_staged(dir.path()).await;
    within("shutdown", app.shutdown()).await.unwrap();
    runs(dir.path()).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_package_that_cannot_be_downloaded_leaves_the_old_version_on_and_can_be_retried() {
    let dir = tempfile::tempdir().unwrap();
    let (lib, extra) = (lib("hi"), Tgz::of("extra").build());
    store_in(dir.path(), &[("lib", &lib)]).await;
    install_bundled(dir.path(), &greeter("0.9.0", &lib));
    let snap = greeter_with("1.0.0", &[("lib", &lib), ("extra", &extra)]);
    let (app, card, _registry, _platform, _model) = proposed(dir.path(), &snap, vec![]).await;
    let why = answer(&app, &card.id, true).await.unwrap_err();
    assert_eq!(
        why,
        "Could not add extra@1.0.0: the npm registry does not have it.\nVersion 0.9.0 is still on."
    );
    assert_eq!(versions(&app).await, [("0.9.0".to_string(), true)]);
    nothing_staged(dir.path()).await;
    within("shutdown", app.shutdown()).await.unwrap();

    let (app, _model, _registry, _platform) =
        app_over(dir.path(), serving(&[("extra", &extra)])).await;
    answer(&app, &card.id, true).await.unwrap();
    let mut now = versions(&app).await;
    now.sort();
    assert_eq!(
        now,
        [("0.9.0".to_string(), false), ("1.0.0".to_string(), true)]
    );
    within("shutdown", app.shutdown()).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_download_of_other_bytes_installs_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let (asked, served) = (lib("hi"), lib("other"));
    let (app, card, _registry, _platform, _model) = proposed(
        dir.path(),
        &greeter("1.0.0", &asked),
        serving(&[("lib", &served)]),
    )
    .await;
    let why = answer(&app, &card.id, true).await.unwrap_err();
    assert_eq!(
        why,
        "Could not add lib@1.0.0: the download did not match what was expected."
    );
    assert!(versions(&app).await.is_empty());
    nothing_staged(dir.path()).await;
    within("shutdown", app.shutdown()).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failing_test_after_the_download_installs_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let lib = lib("");
    let (app, card, _registry, _platform, _model) = proposed(
        dir.path(),
        &greeter("1.0.0", &lib),
        serving(&[("lib", &lib)]),
    )
    .await;
    let why = answer(&app, &card.id, true).await.unwrap_err();
    assert!(why.contains("greets"), "{why}");
    assert!(versions(&app).await.is_empty());
    assert!(!dir.path().join("ext-builds/greeter").exists());
    nothing_staged(dir.path()).await;
    let reviews = app.watch_inbox().borrow().reviews();
    assert!(reviews[0].blocked, "{reviews:?}");
    within("shutdown", app.shutdown()).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn stop_ends_a_stalled_download_and_the_card_can_be_tried_again() {
    let dir = tempfile::tempdir().unwrap();
    let lib = lib("hi");
    let (app, card, registry, _platform, _model) =
        proposed(dir.path(), &greeter("1.0.0", &lib), stalled("lib", &lib)).await;
    allow(&app, &card).await;
    let (progress, can_stop) = downloading(&app, &registry, &card.id).await;
    assert_eq!(progress, "Downloading 1 of 1: lib@1.0.0");
    assert!(can_stop);
    let mut inbox = app.watch_inbox();
    within(
        "the card says what it does",
        inbox.wait_for(|i| {
            i.reviews().iter().any(|r| {
                r.applying && r.can_stop && r.progress.as_deref() == Some(progress.as_str())
            })
        }),
    )
    .await
    .unwrap();
    app.stop_apply(&card.id);
    let mut inbox = app.watch_inbox();
    let seen = tokio::time::timeout(
        std::time::Duration::from_secs(10),
        inbox.wait_for(|i| {
            i.reviews()
                .iter()
                .any(|r| !r.applying && r.reason.is_some())
        }),
    )
    .await
    .expect("stopped within 10 s")
    .unwrap()
    .clone();
    let review = seen.reviews().remove(0);
    assert_eq!(review.reason.as_deref(), Some("Stopped."));
    assert!(!review.blocked);
    assert!(app.install_state(&card.id).is_none());
    assert!(versions(&app).await.is_empty());
    nothing_staged(dir.path()).await;
    within("shutdown", app.shutdown()).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn shutting_down_ends_a_stalled_download_and_the_card_waits_again() {
    let dir = tempfile::tempdir().unwrap();
    let lib = lib("hi");
    let (app, card, registry, _platform, _model) =
        proposed(dir.path(), &greeter("1.0.0", &lib), stalled("lib", &lib)).await;
    allow(&app, &card).await;
    downloading(&app, &registry, &card.id).await;
    tokio::time::timeout(std::time::Duration::from_secs(10), app.shutdown())
        .await
        .expect("shut down within 10 s")
        .unwrap();
    assert!(app.install_state(&card.id).is_none());
    nothing_staged(dir.path()).await;

    let (app, _model, _registry, _platform) = app_over(dir.path(), vec![]).await;
    let mut inbox = app.watch_inbox();
    let seen = within(
        "recovered",
        inbox.wait_for(|i| {
            i.reviews()
                .iter()
                .any(|r| !r.applying && r.reason.is_some())
        }),
    )
    .await
    .unwrap()
    .clone();
    assert_eq!(
        seen.reviews()[0].reason.as_deref(),
        Some("PiDroid stopped while installing this.")
    );
    assert!(versions(&app).await.is_empty());
    within("shutdown", app.shutdown()).await.unwrap();
}

/// Nothing was placed yet, so the version the user turned off meanwhile stays off.
#[tokio::test(flavor = "multi_thread")]
async fn an_install_cut_off_in_its_download_turns_nothing_back_on() {
    let dir = tempfile::tempdir().unwrap();
    let (lib, extra) = (lib("hi"), Tgz::of("extra").build());
    store_in(dir.path(), &[("lib", &lib)]).await;
    install_bundled(dir.path(), &greeter("0.9.0", &lib));
    let snap = greeter_with("1.0.0", &[("lib", &lib), ("extra", &extra)]);
    let (app, card, registry, _platform, _model) =
        proposed(dir.path(), &snap, stalled("extra", &extra)).await;
    allow(&app, &card).await;
    downloading(&app, &registry, &card.id).await;
    app.with_agent(async |a| a.deactivate("greeter").await.unwrap())
        .await
        .unwrap();
    within("shutdown", app.shutdown()).await.unwrap();

    let (app, _model, _registry, _platform) = app_over(dir.path(), vec![]).await;
    let mut inbox = app.watch_inbox();
    within(
        "recovered",
        inbox.wait_for(|i| {
            i.reviews()
                .iter()
                .any(|r| !r.applying && r.reason.is_some())
        }),
    )
    .await
    .unwrap();
    assert_eq!(versions(&app).await, [("0.9.0".to_string(), false)]);
    within("shutdown", app.shutdown()).await.unwrap();
}

/// What is left after the user did `change` to the installed greeter while the packages of an approved update
/// downloaded, and the download then finished: the versions installed, the card if one still waits, and the reasons of
/// the withdrawals.
async fn changed_while_downloading(
    dir: &Path,
    installed: &[&str],
    change: impl AsyncFnOnce(&Agent),
) -> (Vec<(String, bool)>, Option<UiReview>, Vec<String>) {
    let (lib, extra) = (lib("hi"), Tgz::of("extra").build());
    store_in(dir, &[("lib", &lib)]).await;
    for version in installed {
        install_bundled(dir, &greeter(version, &lib));
    }
    let snap = greeter_with("1.0.0", &[("lib", &lib), ("extra", &extra)]);
    let gate = Arc::new(Notify::new());
    let mut served = serving(&[("extra", &extra)]);
    served[0].1 = Served::Held {
        gate: gate.clone(),
        body: extra,
    };
    let (app, card, registry, _platform, _model) = proposed(dir, &snap, served).await;
    allow(&app, &card).await;
    downloading(&app, &registry, &card.id).await;
    app.with_agent(async |a| change(a).await).await.unwrap();
    gate.notify_one();
    let mut inbox = app.watch_inbox();
    let seen = within(
        "the install ended",
        inbox.wait_for(|i| i.reviews().iter().all(|r| !r.applying)),
    )
    .await
    .unwrap()
    .clone();
    let withdrawn = app
        .with_agent(async |a| {
            a.notices()
                .unwrap()
                .into_iter()
                .filter(|n| n.kind == NoticeKind::ReviewWithdrawn)
                .map(|n| n.detail["reason"].as_str().unwrap().to_string())
                .collect()
        })
        .await
        .unwrap();
    let mut now = versions(&app).await;
    now.sort();
    assert!(!dir.join("ext-builds/greeter/1.0.0").exists());
    within("shutdown", app.shutdown()).await.unwrap();
    (now, seen.reviews().pop(), withdrawn)
}

#[tokio::test(flavor = "multi_thread")]
async fn deleting_the_extension_while_an_update_downloads_does_not_bring_it_back() {
    let dir = tempfile::tempdir().unwrap();
    let (versions, review, withdrawn) =
        changed_while_downloading(dir.path(), &["0.9.0"], async |a| {
            a.delete_extension("greeter", None).await.unwrap()
        })
        .await;
    assert!(versions.is_empty(), "{versions:?}");
    assert!(review.is_none(), "{review:?}");
    assert_eq!(
        withdrawn,
        ["The version of greeter it would update is no longer installed."]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn switching_versions_while_an_update_downloads_withdraws_it() {
    let dir = tempfile::tempdir().unwrap();
    let (versions, review, withdrawn) =
        changed_while_downloading(dir.path(), &["0.8.0", "0.9.0"], async |a| {
            a.activate("greeter", "0.8.0").await.unwrap()
        })
        .await;
    assert_eq!(
        versions,
        [("0.8.0".to_string(), true), ("0.9.0".to_string(), false)]
    );
    assert!(review.is_none(), "{review:?}");
    assert_eq!(withdrawn, ["Another version of greeter is turned on now."]);
}

#[tokio::test(flavor = "multi_thread")]
async fn turning_the_extension_off_while_an_update_downloads_asks_again() {
    let dir = tempfile::tempdir().unwrap();
    let (versions, review, withdrawn) =
        changed_while_downloading(dir.path(), &["0.9.0"], async |a| {
            a.deactivate("greeter").await.unwrap()
        })
        .await;
    assert_eq!(versions, [("0.9.0".to_string(), false)]);
    let review = review.expect("the card waits again");
    assert_eq!(
        review.reason.as_deref(),
        Some("greeter changed while this was being installed. Look at it again.")
    );
    assert!(!review.blocked);
    assert!(withdrawn.is_empty(), "{withdrawn:?}");
}

const PASS: &str = "correct horse battery staple";

/// An export of `dir`, restored as a whole or in `parts` over `onto`.
fn export_and_restore(dir: &Path, onto: &Path, parts: &[Part]) {
    export::debug_set_work_factor(Some(10));
    let archive = onto.join("backup.age");
    export::export_dir(dir, &archive, PASS).unwrap();
    let confirm = RestoreConfirm::Digest(export::inspect_archive(&archive, PASS).unwrap().digest);
    export::restore_with_keys(
        onto,
        &archive,
        PASS,
        confirm,
        &parts.iter().copied().collect(),
        &|| unreachable!("the backup holds no keys"),
    )
    .unwrap();
}

/// The packages waiting to be stored, by name.
fn incoming(dir: &Path) -> Vec<String> {
    let entries = std::fs::read_dir(dir.join("packages/incoming"));
    let mut names: Vec<String> = entries
        .into_iter()
        .flatten()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

/// The name a backup gives the package whose compressed file is `bytes`.
fn backed_up(bytes: &[u8]) -> String {
    let hex: String = Sha512::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    format!("{hex}.tgz")
}

#[tokio::test(flavor = "multi_thread")]
async fn a_restored_extension_is_built_from_the_backup_with_no_registry() {
    let from = installed().await;
    // The record of this device's builds is not the user's data.
    std::fs::write(from.path().join("build-memory.json"), "{}").unwrap();
    let to = tempfile::tempdir().unwrap();
    export_and_restore(from.path(), to.path(), &Part::ALL);
    assert!(!to.path().join("build-memory.json").exists());
    assert_eq!(incoming(to.path()), [backed_up(&lib("hello from lib"))]);
    assert!(!to.path().join("packages/downloaded").exists());
    // A second backup, before anything was built, still carries it.
    let again = tempfile::tempdir().unwrap();
    export_and_restore(to.path(), again.path(), &Part::ALL);
    for dir in [to.path(), again.path()] {
        runs(dir).await;
        assert!(incoming(dir).is_empty());
        assert!(build_dir(dir).join("build.json").is_file());
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_restore_without_the_extensions_keeps_the_devices_packages() {
    let (from, to) = (installed().await, tempfile::tempdir().unwrap());
    store(to.path());
    let kept = to.path().join("packages/incoming");
    std::fs::create_dir_all(&kept).unwrap();
    std::fs::write(kept.join("device.tgz"), b"mine").unwrap();
    export_and_restore(from.path(), to.path(), &[Part::Files]);
    assert_eq!(incoming(to.path()), ["device.tgz"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_package_that_is_not_what_the_lock_names_is_not_used() {
    let from = installed().await;
    let to = tempfile::tempdir().unwrap();
    export_and_restore(from.path(), to.path(), &Part::ALL);
    let file = to
        .path()
        .join("packages/incoming")
        .join(backed_up(&lib("hello from lib")));
    std::fs::write(&file, lib("something else")).unwrap();
    let (cfg, _model) = config(to.path(), 0, None).await;
    let agent = start(cfg).await;
    let why = version(&agent).load_error.expect("it says why");
    assert!(why.contains("lib@1.0.0"), "{why}");
    assert!(!loaded(&agent).await);
    assert!(!build_dir(to.path()).exists());
    assert!(incoming(to.path()).is_empty());
    within("close", agent.close()).await.unwrap();
}
