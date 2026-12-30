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
use pidroid_core::ext::{api_stamp, ExtensionStore, ExtensionVersion, Snapshot};
use pidroid_core::jsbuild::packages::{tarball_url, REGISTRY};
use pidroid_core::policy::PolicyStore;
use pidroid_core::waker::RecordingPlatform;
use serde_json::{json, Value};
use sha2::{Digest as _, Sha512};
use test_support::{MockRegistry, ScriptedServer};

use crate::common::review::{proposals, Proposal};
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
    // Turned on again with no more memory, it says the same and stays on.
    let e = within("activate", agent.activate("greeter", "1.0.0"))
        .await
        .unwrap_err();
    assert!(e.to_string().contains("1 MB is free"), "{e}");
    assert!(version(&agent).active);
    within("close", agent.close()).await.unwrap();

    // The next start, with memory again.
    runs(dir.path()).await;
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
    let model =
        ScriptedServer::start(vec![("/v1/messages", vec![script(PROPOSE), script(HELLO)])]).await;
    let registry = MockRegistry::start(vec![]).await;
    let mut cfg = common::test_config(dir, &model.origin());
    cfg.converter = Arc::new(ChildRunner::new(env!("CARGO_BIN_EXE_pidroid-convert")));
    cfg.origin_rewrites
        .push((REGISTRY.into(), registry.origin()));
    let app = App::new(AppConfig::new(cfg, RecordingPlatform::new()));
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    (app, model, registry)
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
