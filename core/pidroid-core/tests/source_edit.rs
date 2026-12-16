//! The `source-edit` built-in's host function `source_propose`: it reads a commit of PiDroid's repository (the working
//! copy at `/files/repos/pidroid`, seeded at the first start), checks it against the shipped commit and stages its
//! `runtime-js/src` as the overlay. Only `source-edit` may call it. The overlay's own rules are unit-tested in
//! `jsbuild/proposal.rs`; this goes through the booted agent's host table and the real repository.

mod common;

use common::{
    commit_append, git, script, test_config, tool_calls_sse, tool_results, within, working_copy,
};

use std::path::Path;

use pidroid_core::agent::Agent;
use pidroid_core::jsbuild::{
    BaseManifest, GenMeta, GenerationStore, Overlay, OverlayEntry, SmokeResults,
};
use pidroid_core::runtime::Message;
use serde_json::{json, Value};
use test_support::ScriptedServer;

/// A file of the base's `src/` that exists in every build.
const FILE: &str = "src/host.ts";

const HELLO: &str = include_str!("fixtures/anthropic_hello.sse");

fn propose(description: &str) -> (&'static str, Value) {
    (
        "propose_source_change",
        json!({ "description": description }),
    )
}

fn propose_ref(description: &str, r: &str) -> (&'static str, Value) {
    (
        "propose_source_change",
        json!({ "description": description, "ref": r }),
    )
}

/// An agent whose model makes one tool call per step, in order; [`step`] runs the next. The first start seeds the
/// repository.
async fn start(dir: &Path, calls: Vec<(&'static str, Value)>) -> (Agent, ScriptedServer) {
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
    let mut cfg = test_config(dir, &server.origin());
    cfg.debug_skip_source_repo = false;
    let agent = within("start", Agent::start(cfg)).await.unwrap();
    (agent, server)
}

/// Runs the model's next call and returns the tool's result text. The host function answers only a running
/// `propose_source_change` call (the gate's lease token names it), so the tests go through the tool.
async fn step(agent: &Agent, n: usize) -> String {
    within("submit", agent.submit("go", &format!("r{n}"), None))
        .await
        .unwrap();
    tool_results(agent).await.pop().expect("a tool result")
}

/// A host call as a caller of its own claims it, without a tool call behind it.
async fn claim(agent: &Agent, name: &str, args: Value) -> Result<Value, String> {
    let out = agent
        .debug_host_call(name, Message::json(args.to_string()))
        .await?;
    Ok(serde_json::from_str(&out.json).unwrap())
}

fn manifest(dir: &Path) -> BaseManifest {
    serde_json::from_slice(&std::fs::read(dir.join("js/base/manifest.json")).unwrap()).unwrap()
}

/// Installs and activates a generation that edits `FILE` and adds `src/overlay-new.ts`.
fn install_overlay(dir: &Path) {
    let m = manifest(dir);
    let mut o = Overlay::default();
    o.files.insert(
        FILE.into(),
        OverlayEntry::Edited {
            bytes: b"// from the overlay\n".to_vec(),
            base_hash: m.files[FILE].clone(),
        },
    );
    o.files.insert(
        "src/overlay-new.ts".into(),
        OverlayEntry::New {
            bytes: b"export const n = 1;\n".to_vec(),
        },
    );
    let meta = GenMeta {
        base_commit: m.repo_commit.clone(),
        commit: m.repo_commit.clone(),
        interface: m.interface_version,
        created_ms: 1,
        smoke: SmokeResults { results: vec![] },
        snapshot_digest: "d".into(),
        description: "d".into(),
    };
    GenerationStore::open(dir)
        .unwrap()
        .install(&o, meta)
        .unwrap();
}

/// The `ext` argument is a claim any caller can make: the core attributes the call by the gate's record of the
/// tool call behind it, so a claim without a running `propose_source_change` call is refused. `source_edit` is not in
/// the host table.
#[tokio::test]
async fn only_source_edit_may_call_the_host_fn() {
    let dir = tempfile::tempdir().unwrap();
    let (agent, _s) = start(dir.path(), vec![]).await;
    let args = json!({"description": "d"});
    for ext in [
        json!("extension-install"),
        json!("fs-tools"),
        json!(7),
        Value::Null,
    ] {
        let mut a = args.clone();
        a["ext"] = ext.clone();
        let e = claim(&agent, "source_propose", a).await.unwrap_err();
        assert!(
            e.starts_with("BadHandle: only source-edit"),
            "source_propose {ext}: {e}"
        );
    }
    // The right claim, with no tool call, or a made-up lease token.
    for call in [None, Some("0123456789abcdef0123456789abcdef")] {
        let mut a = args.clone();
        a["ext"] = json!("source-edit");
        if let Some(c) = call {
            a["call"] = json!(c);
        }
        let e = claim(&agent, "source_propose", a).await.unwrap_err();
        assert!(e.starts_with("BadHandle: only a running"), "{call:?}: {e}");
    }
    assert!(claim(&agent, "source_edit", json!({"path": FILE}))
        .await
        .is_err());
    within("close", agent.close()).await.unwrap();
}

/// `js_overlay_export` answers only a running `open_pull_request` call of `github`: the `ext` argument
/// is a claim, and a call without a lease of that tool (none, a made-up token, or another tool's) is refused, whatever
/// overlay is installed.
#[tokio::test]
async fn only_github_may_export_the_overlay() {
    let dir = tempfile::tempdir().unwrap();
    let (agent, _s) = start(dir.path(), vec![]).await;
    install_overlay(dir.path());
    for ext in [
        json!("source-edit"),
        json!("extension-install"),
        json!(7),
        Value::Null,
    ] {
        let e = claim(&agent, "js_overlay_export", json!({ "ext": ext }))
            .await
            .unwrap_err();
        assert!(
            e.starts_with("BadHandle: only a running open_pull_request tool call of github"),
            "{ext}: {e}"
        );
    }
    for call in [None, Some("0123456789abcdef0123456789abcdef")] {
        let mut a = json!({ "ext": "github" });
        if let Some(c) = call {
            a["call"] = json!(c);
        }
        let e = claim(&agent, "js_overlay_export", a).await.unwrap_err();
        assert!(
            e.starts_with("BadHandle: only a running open_pull_request"),
            "{call:?}: {e}"
        );
        assert!(!e.contains("overlay-new"), "no source in a refusal: {e}");
    }
    within("close", agent.close()).await.unwrap();
}

/// The shipped commit's id and its first 12 digits.
fn shipped(dir: &Path) -> (String, String) {
    let id = manifest(dir).repo_commit;
    let short = id[..12].to_string();
    (id, short)
}

fn card_of(agent: &Agent) -> std::sync::Arc<pidroid_core::jsbuild::card::SourceCard> {
    agent.source_proposals().card().expect("a card")
}

#[tokio::test]
async fn a_commit_on_the_shipped_base_reaches_the_card() {
    let dir = tempfile::tempdir().unwrap();
    let (agent, _s) = start(
        dir.path(),
        vec![propose("a comment"), propose_ref("again", "main")],
    )
    .await;
    let commit = commit_append(dir.path(), FILE, "\n// by the agent\n");
    let t = step(&agent, 0).await;
    assert!(
        t.starts_with(&format!(
            "Proposed commit {}: 1 changed file (edited {FILE})",
            &commit[..12]
        )),
        "{t}"
    );
    let c = card_of(&agent);
    assert_eq!(c.description, "a comment");
    assert_eq!(c.commit, &commit[..12]);
    assert_eq!(c.from_commit, shipped(dir.path()).1);
    assert_eq!(c.files.len(), 1);
    assert_eq!(
        (c.files[0].path.as_str(), c.files[0].status.as_str()),
        (FILE, "edited")
    );
    assert_eq!(c.outside_src, 0);
    assert!(c.build_ok && c.smoke.iter().all(|s| s.ok), "{:?}", c.smoke);
    // The commit's objects are in Rust's own store now, whatever happens to the working copy.
    let store = pidroid_core::jsbuild::repo::store_dir(dir.path());
    assert_eq!(git(&store, &["cat-file", "-t", &commit]), "commit");
    // A branch name is a ref too, and gives the same commit.
    let t = step(&agent, 1).await;
    assert!(t.contains(&commit[..12]), "{t}");
    within("close", agent.close()).await.unwrap();
}

#[tokio::test]
async fn a_commit_from_an_unrelated_history_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let (agent, _s) = start(dir.path(), vec![propose("unrelated")]).await;
    let work = working_copy(dir.path());
    git(&work, &["checkout", "-q", "--orphan", "other"]);
    std::fs::write(work.join("runtime-js").join(FILE), "export {};\n").unwrap();
    git(&work, &["add", "-A"]);
    git(&work, &["commit", "-q", "-m", "A different history"]);
    let (_, short) = shipped(dir.path());
    let t = step(&agent, 0).await;
    assert_eq!(
        t,
        format!(
            "This commit isn't based on the PiDroid version you have installed ({short}). Rebase it onto the tag pidroid-base-{short} and propose again."
        )
    );
    assert!(agent.source_proposals().card().is_none());
    within("close", agent.close()).await.unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn a_symlink_under_src_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let (agent, _s) = start(dir.path(), vec![propose("a link")]).await;
    let work = working_copy(dir.path());
    std::os::unix::fs::symlink("host.ts", work.join("runtime-js/src/link.ts")).unwrap();
    git(&work, &["add", "-A"]);
    git(&work, &["commit", "-q", "-m", "A link"]);
    let t = step(&agent, 0).await;
    assert_eq!(
        t,
        "runtime-js/src/link.ts is a symlink; only regular files can be installed."
    );
    assert!(agent.source_proposals().card().is_none());
    within("close", agent.close()).await.unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn a_symlink_in_place_of_src_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let (agent, _s) = start(dir.path(), vec![propose("no src")]).await;
    let work = working_copy(dir.path());
    std::fs::remove_dir_all(work.join("runtime-js/src")).unwrap();
    std::os::unix::fs::symlink("/tmp", work.join("runtime-js/src")).unwrap();
    git(&work, &["add", "-A"]);
    git(&work, &["commit", "-q", "-m", "src is a link"]);
    let t = step(&agent, 0).await;
    assert_eq!(
        t,
        "runtime-js/src is a symlink; only regular files can be installed."
    );
    assert!(agent.source_proposals().card().is_none());
    within("close", agent.close()).await.unwrap();
}

#[tokio::test]
async fn files_outside_src_are_counted_not_installed() {
    let dir = tempfile::tempdir().unwrap();
    let (agent, _s) = start(dir.path(), vec![propose("two places")]).await;
    let work = working_copy(dir.path());
    std::fs::write(work.join("runtime-js/NOTES.md"), "notes\n").unwrap();
    std::fs::write(work.join("README.md"), "changed\n").unwrap();
    let mut text = std::fs::read_to_string(work.join("runtime-js").join(FILE)).unwrap();
    text.push_str("\n// x\n");
    std::fs::write(work.join("runtime-js").join(FILE), text).unwrap();
    git(&work, &["add", "-A"]);
    git(&work, &["commit", "-q", "-m", "Code and notes"]);
    let t = step(&agent, 0).await;
    assert!(t.contains(": 1 changed file ("), "{t}");
    assert!(
        t.contains("also changes 2 files outside runtime-js/src"),
        "{t}"
    );
    let c = card_of(&agent);
    // One file installed; runtime-js/NOTES.md and the root README.md are counted.
    assert_eq!(c.files.len(), 1);
    assert_eq!(c.outside_src, 2);
    within("close", agent.close()).await.unwrap();
}

#[tokio::test]
async fn a_deleted_working_copy_refuses_and_the_generation_keeps_running() {
    let dir = tempfile::tempdir().unwrap();
    // The first start seeds the repository; a generation is then installed and the agent starts again on it.
    let (first, _s) = start(dir.path(), vec![]).await;
    within("close", first.close()).await.unwrap();
    install_overlay(dir.path());
    let (agent, _s) = start(dir.path(), vec![propose("nothing there")]).await;
    let boots = agent.debug_boots();
    assert_eq!(
        GenerationStore::peek_or_empty(dir.path()).active_generation(),
        Some(1)
    );
    std::fs::remove_dir_all(working_copy(dir.path())).unwrap();
    let t = step(&agent, 0).await;
    assert_eq!(t, "There is no PiDroid repository at /files/repos/pidroid.");
    assert!(agent.source_proposals().card().is_none());
    assert_eq!(agent.debug_boots(), boots);
    assert_eq!(
        GenerationStore::peek_or_empty(dir.path()).active_generation(),
        Some(1)
    );
    within("close", agent.close()).await.unwrap();
}

#[tokio::test]
async fn a_corrupt_object_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let (agent, _s) = start(dir.path(), vec![propose("corrupt")]).await;
    let work = working_copy(dir.path());
    commit_append(dir.path(), FILE, "\n// real\n");
    // The new file's blob is replaced by another valid object's bytes: a well-formed object whose content no longer
    // hashes to its name.
    let blob = git(&work, &["rev-parse", &format!("HEAD:runtime-js/{FILE}")]);
    let other = {
        let mut child = std::process::Command::new("git")
            .args(["hash-object", "-w", "--stdin"])
            .current_dir(&work)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_SYSTEM", "/dev/null")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        use std::io::Write;
        child
            .stdin
            .take()
            .unwrap()
            .write_all(b"// something else\n")
            .unwrap();
        let out = child.wait_with_output().unwrap();
        String::from_utf8(out.stdout).unwrap().trim().to_string()
    };
    let loose = |id: &str| work.join(".git/objects").join(&id[..2]).join(&id[2..]);
    let bytes = std::fs::read(loose(&other)).unwrap();
    std::fs::remove_file(loose(&blob)).unwrap();
    std::fs::write(loose(&blob), bytes).unwrap();
    let t = step(&agent, 0).await;
    assert!(t.contains("does not match its hash"), "{t}");
    assert!(agent.source_proposals().card().is_none());
    within("close", agent.close()).await.unwrap();
}

#[tokio::test]
async fn the_card_lists_commit_messages() {
    let dir = tempfile::tempdir().unwrap();
    let (agent, _s) = start(dir.path(), vec![propose("three commits")]).await;
    let work = working_copy(dir.path());
    let long = "x".repeat(300);
    for (n, message) in [
        "First change",
        "Second change\n\nA body that is not shown.",
        &long,
    ]
    .into_iter()
    .enumerate()
    {
        let file = work.join("runtime-js").join(FILE);
        let mut text = std::fs::read_to_string(&file).unwrap();
        text.push_str(&format!("// {n}\n"));
        std::fs::write(&file, text).unwrap();
        git(&work, &["commit", "-q", "-a", "-m", message]);
    }
    step(&agent, 0).await;
    let c = card_of(&agent);
    assert_eq!(c.messages.len(), 3);
    assert_eq!(&c.messages[..2], ["First change", "Second change"]);
    assert_eq!(c.messages[2], "x".repeat(200));
    within("close", agent.close()).await.unwrap();
}

/// A ref is a branch, a tag, HEAD or a commit id; revision syntax and anything else is refused.
#[tokio::test]
async fn refs_are_branches_tags_head_or_commit_ids() {
    let dir = tempfile::tempdir().unwrap();
    let calls = vec![
        propose_ref("bad", "HEAD~1"),
        propose_ref("bad", "main..HEAD"),
        propose_ref("missing", "nope"),
        propose_ref("branch", "feature"),
        propose_ref("tag", "v1"),
    ];
    let (agent, _s) = start(dir.path(), calls).await;
    let work = working_copy(dir.path());
    let on_feature = commit_append(dir.path(), FILE, "\n// feature\n");
    git(&work, &["branch", "feature"]);
    git(&work, &["tag", "v1"]);
    // HEAD (main) moves back to the shipped commit: only the named refs reach the new commit.
    git(&work, &["reset", "-q", "--hard", "HEAD~1"]);
    for n in 0..2 {
        let t = step(&agent, n).await;
        assert!(
            t.contains("is not a branch, a tag, HEAD or a 40-digit commit id"),
            "{t}"
        );
    }
    assert_eq!(
        step(&agent, 2).await,
        "There is no branch or tag named nope in the repository."
    );
    for n in 3..5 {
        let t = step(&agent, n).await;
        assert!(t.contains(&on_feature[..12]), "{t}");
    }
    assert_eq!(card_of(&agent).commit, on_feature[..12]);
    within("close", agent.close()).await.unwrap();
}

#[tokio::test]
async fn a_merge_commit_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let (agent, _s) = start(dir.path(), vec![propose("merge")]).await;
    let work = working_copy(dir.path());
    git(&work, &["checkout", "-q", "-b", "side"]);
    commit_append(dir.path(), FILE, "\n// side\n");
    git(&work, &["checkout", "-q", "main"]);
    std::fs::write(work.join("README.md"), "main\n").unwrap();
    git(&work, &["add", "-A"]);
    git(&work, &["commit", "-q", "-m", "Main"]);
    git(&work, &["merge", "-q", "--no-ff", "-m", "Merge", "side"]);
    let t = step(&agent, 0).await;
    assert!(
        t.contains("merge commit") && t.contains("pidroid-base-"),
        "{t}"
    );
    assert!(agent.source_proposals().card().is_none());
    within("close", agent.close()).await.unwrap();
}

#[tokio::test]
async fn proposing_what_already_runs_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let (agent, _s) = start(
        dir.path(),
        vec![propose("nothing"), propose("  "), propose("nothing")],
    )
    .await;
    // HEAD is the shipped commit itself.
    assert_eq!(
        step(&agent, 0).await,
        "this commit's runtime-js/src is the same as what runs now"
    );
    assert!(step(&agent, 1).await.contains("description"));
    // A commit that changes nothing in runtime-js/src.
    let work = working_copy(dir.path());
    std::fs::write(work.join("README.md"), "docs only\n").unwrap();
    git(&work, &["add", "-A"]);
    git(&work, &["commit", "-q", "-m", "Docs"]);
    assert_eq!(
        step(&agent, 2).await,
        "this commit's runtime-js/src is the same as what runs now"
    );
    within("close", agent.close()).await.unwrap();
}
