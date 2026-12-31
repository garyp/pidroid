//! The `git` built-in in the real runtime: isomorphic-git over the VFS and the runtime's `fetch`, against a loopback
//! git smart-HTTP server (`tests/fixtures/git_server.mjs`: Node over `git http-backend`, a repository of 300 files).
//! The remote's address is `http://git.test`, rewritten to the loopback server (the SSRF filter refuses loopback).

use crate::common;

use common::git_server::{script_git_ok, GitServer};
use common::{script, test_config, tool_call_sse, tool_calls_sse, tool_results, within};

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant};

use pidroid_core::agent::{Agent, SubmitOutcome};
use pidroid_core::broker::capability::Mode;
use pidroid_core::broker::path::{self, Verb};
use pidroid_core::broker::{ApprovalAnswer, GrantScope};
use pidroid_core::runtime_child::{DesktopSpawner, RemoteFactory};
use serde_json::{json, Value};
use test_support::ScriptedServer;

const HELLO: &str = include_str!("fixtures/anthropic_hello.sse");
const REMOTE: &str = "http://git.test";

/// Runs one model call as a turn of its own and returns the tool's result text.
async fn step(agent: &Agent, n: usize) -> String {
    let outcome = within("submit", agent.submit("go", &format!("r{n}"), None))
        .await
        .unwrap();
    assert_eq!(outcome, SubmitOutcome::Answered, "step {n}");
    tool_results(agent).await.pop().expect("a tool result")
}

fn grant(agent: &Agent, verb: Verb, vfs: &str) {
    agent
        .grants()
        .set(common::spec(
            verb,
            path::fs(vfs).unwrap(),
            Mode::Allow,
            GrantScope::Always,
        ))
        .unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn git_clone_commit_push_in_the_runtime() {
    let server = GitServer::start();
    let dir = tempfile::tempdir().unwrap();
    let url = format!("{REMOTE}/demo.git");
    let repo = "/files/repos/demo";
    // Deferred tools are reached from a `codemode` script (`tools.git`); each script makes one call.
    let git = |op: &str, args: Value| {
        let call = json!({"op": op, "dir": repo, "args": args});
        json!({"code": format!("text(JSON.stringify(await tools.git({call})));")})
    };
    let calls = vec![
        ("codemode", git("clone", json!({"url": url}))),
        (
            "codemode",
            json!({"code": format!(
                "text(JSON.stringify(await tools.write({{ path: {:?}, content: \"pushed from QuickJS\\n\" }})));",
                format!("{repo}/NOTES.md")
            )}),
        ),
        ("codemode", git("add", json!({"filepath": "NOTES.md"}))),
        (
            "codemode",
            git("branch", json!({"ref": "feature", "checkout": true})),
        ),
        ("codemode", git("commit", json!({"message": "Add notes"}))),
        (
            "codemode",
            git("push", json!({"url": url, "ref": "feature"})),
        ),
        (
            "codemode",
            git(
                "push",
                json!({"url": url, "ref": "feature", "remoteRef": "refs/heads/main"}),
            ),
        ),
        (
            "codemode",
            git(
                "push",
                json!({"url": url, "ref": "feature", "remoteRef": "refs/heads/feature", "force": true}),
            ),
        ),
    ];
    let scripts = calls
        .iter()
        .flat_map(|c| {
            vec![
                script(&tool_calls_sse(std::slice::from_ref(c))),
                script(HELLO),
            ]
        })
        .collect();
    let model = ScriptedServer::start(vec![("/v1/messages", scripts)]).await;
    let mut cfg = test_config(dir.path(), &model.origin());
    cfg.origin_rewrites
        .push((REMOTE.into(), server.url.clone()));
    let agent = within("start", Agent::start(cfg)).await.unwrap();
    common::set_origin(&agent.grants(), REMOTE, Mode::Allow, GrantScope::Always).unwrap();
    grant(&agent, Verb::Write, "/files");
    grant(&agent, Verb::Read, "/files");

    let started = Instant::now();
    let cloned = step(&agent, 0).await;
    let clone_ms = started.elapsed().as_millis();
    assert!(!cloned.contains("rror"), "clone: {cloned}");
    step(&agent, 1).await;
    for n in 2..=4 {
        let r = step(&agent, n).await;
        assert!(
            !r.contains("Error") && !r.contains("error"),
            "step {n}: {r}"
        );
    }
    let started = Instant::now();
    let pushed = step(&agent, 5).await;
    let push_ms = started.elapsed().as_millis();
    assert!(script_git_ok(&pushed), "push: {pushed}");
    println!("git timing: clone {clone_ms} ms, push {push_ms} ms");

    // `main` moves onto a commit the remote already has: a fast-forward, so nothing asks.
    let merged = step(&agent, 6).await;
    assert!(script_git_ok(&merged), "fast-forward: {merged}");

    // A force push asks although the standing grant covers the whole origin.
    let before = tool_results(&agent).await.len();
    let outcome = within("submit", agent.submit("go", "r7", None))
        .await
        .unwrap();
    assert_eq!(outcome, SubmitOutcome::Parked, "the force push asks");
    let approvals = agent.approvals();
    let cards = approvals.pending().unwrap();
    assert_eq!(cards.len(), 1, "{cards:?}");
    let card = &cards[0];
    assert!(card.always_allowed && card.once_allowed, "{card:?}");
    assert_eq!(
        card.agent_says.as_deref(),
        Some("Force push to branch feature")
    );
    assert_eq!(card.what, "git wants to use a permission defined by git");
    // What is overwritten is said by the built-in, in its rows.
    assert_eq!(
        card.request.to_string(),
        "call /ext/git/force-push/http/git.test/demo.git"
    );
    assert_eq!(
        card.request.card().expect("its own permission").rows,
        [
            ("repository".to_owned(), url.to_owned()),
            ("branch to overwrite".to_owned(), "feature".to_owned()),
        ]
    );
    approvals
        .answer(&card.id, ApprovalAnswer::Allow(GrantScope::Once))
        .await
        .unwrap();
    let forced = within("force push", async {
        loop {
            let mut results = tool_results(&agent).await;
            if results.len() > before {
                return results.pop().expect("a tool result");
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await;
    assert!(script_git_ok(&forced), "force push: {forced}");

    // A real git client sees the branch on the server with the pushed commit.
    let check = tempfile::tempdir().unwrap();
    let out = Command::new("git")
        .args([
            "clone",
            "--branch",
            "feature",
            &format!("{}/demo.git", server.url),
        ])
        .arg(check.path().join("c"))
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let notes = std::fs::read_to_string(check.path().join("c/NOTES.md")).unwrap();
    assert_eq!(notes, "pushed from QuickJS\n");
    assert!(check.path().join("c/src/module-14/file-299.ts").exists());
    within("close", agent.close()).await.unwrap();
}

/// github.com is rewritten to the loopback fixture. With the GitHub token saved, git's requests carry `Basic
/// base64(x-access-token:<token>)`; with none saved, a clone still works and sends no `authorization`.
#[tokio::test(flavor = "multi_thread")]
async fn git_to_github_com_signs_in_with_the_saved_token_and_reads_without_one() {
    const GITHUB: &str = "https://github.com";
    let mut server = GitServer::start();
    let dir = tempfile::tempdir().unwrap();
    let url = format!("{GITHUB}/demo.git");
    let clone = |to: &str| {
        let call = json!({"op": "clone", "dir": to, "args": {"url": url}});
        (
            "codemode",
            json!({"code": format!("text(JSON.stringify(await tools.git({call})));")}),
        )
    };
    let scripts = [clone("/files/repos/signed"), clone("/files/repos/public")]
        .iter()
        .flat_map(|c| {
            vec![
                script(&tool_calls_sse(std::slice::from_ref(c))),
                script(HELLO),
            ]
        })
        .collect();
    let model = ScriptedServer::start(vec![("/v1/messages", scripts)]).await;
    let mut cfg = test_config(dir.path(), &model.origin());
    cfg.origin_rewrites
        .push((GITHUB.into(), server.url.clone()));
    let agent = within("start", Agent::start(cfg)).await.unwrap();
    common::set_origin(&agent.grants(), GITHUB, Mode::Allow, GrantScope::Always).unwrap();
    grant(&agent, Verb::Write, "/files");
    grant(&agent, Verb::Read, "/files");

    agent
        .secrets()
        .set(github_token_binding(), "test-key")
        .unwrap();
    let cloned = step(&agent, 0).await;
    assert!(!cloned.contains("rror"), "signed clone: {cloned}");
    let signed = server.authorizations();
    assert!(!signed.is_empty());
    for a in &signed {
        // base64("x-access-token:test-key")
        assert_eq!(a.as_deref(), Some("Basic eC1hY2Nlc3MtdG9rZW46dGVzdC1rZXk="));
    }

    agent.secrets().remove("github-token").unwrap();
    let cloned = step(&agent, 1).await;
    assert!(!cloned.contains("rror"), "public clone: {cloned}");
    let after = server.authorizations();
    assert!(after.len() > signed.len());
    for a in &after[signed.len()..] {
        assert_eq!(a, &None, "no token saved, so no authorization is sent");
    }
    within("close", agent.close()).await.unwrap();
}

/// With no MCP server configured, `tool_search` is still among the tools (the built-in `git` is deferred), and a
/// search for `isomorphic-git` loads `git`.
#[tokio::test(flavor = "multi_thread")]
async fn tool_search_loads_git_with_no_mcp_server() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![(
        "/v1/messages",
        vec![
            script(&tool_call_sse(
                "tool_search",
                &json!({"query": "isomorphic-git"}),
            )),
            script(HELLO),
        ],
    )])
    .await;
    let agent = within(
        "start",
        Agent::start(test_config(dir.path(), &model.origin())),
    )
    .await
    .unwrap();
    let extensions = within("extensions", agent.debug_extensions())
        .await
        .unwrap();
    assert!(extensions.contains_key("tool-search"), "{extensions:?}");
    let found = step(&agent, 0).await;
    assert!(found.contains("- git:"), "{found}");
    within("close", agent.close()).await.unwrap();
}

/// A git agent whose model loads the deferred `git` tool and then calls it once per entry of `calls`. Only the
/// remote is granted: writing under `/files` asks.
async fn folder_agent(
    dir: &std::path::Path,
    server: &GitServer,
    calls: &[Value],
) -> (Agent, ScriptedServer) {
    let mut scripts = vec![script(&tool_call_sse(
        "tool_search",
        &json!({"query": "isomorphic-git"}),
    ))];
    for call in calls {
        scripts.push(script(&tool_call_sse("git", call)));
        scripts.push(script(HELLO));
    }
    let model = ScriptedServer::start(vec![("/v1/messages", scripts)]).await;
    let mut cfg = test_config(dir, &model.origin());
    cfg.origin_rewrites
        .push((REMOTE.into(), server.url.clone()));
    let agent = within("start", Agent::start(cfg)).await.unwrap();
    common::set_origin(&agent.grants(), REMOTE, Mode::Allow, GrantScope::Always).unwrap();
    (agent, model)
}

async fn submit(agent: &Agent, n: usize) -> SubmitOutcome {
    within("submit", agent.submit("go", &format!("r{n}"), None))
        .await
        .unwrap()
}

async fn answer_the_card(agent: &Agent, answer: ApprovalAnswer) -> String {
    let pending = agent.approvals().pending().unwrap();
    let [card] = pending.as_slice() else {
        panic!("one card expected: {pending:?}");
    };
    let what = card.description.clone();
    within("answer", agent.approvals().answer(&card.id, answer))
        .await
        .unwrap();
    within("resume", agent.resume()).await.unwrap();
    what
}

/// A clone writes hundreds of files and asks once, for its folder.
#[tokio::test(flavor = "multi_thread")]
async fn a_clone_asks_once_for_its_folder() {
    let server = GitServer::start();
    let dir = tempfile::tempdir().unwrap();
    let repo = "/files/repos/demo";
    let calls =
        [json!({"op": "clone", "dir": repo, "args": {"url": format!("{REMOTE}/demo.git")}})];
    let (agent, _model) = folder_agent(dir.path(), &server, &calls).await;

    assert_eq!(submit(&agent, 0).await, SubmitOutcome::Parked);
    let what = answer_the_card(&agent, ApprovalAnswer::Allow(GrantScope::Once)).await;
    assert_eq!(
        what,
        format!("Create and change files in {repo} and its subfolders")
    );

    let pending = agent.approvals().pending().unwrap();
    assert!(pending.is_empty(), "{pending:?}");
    let result = tool_results(&agent).await.pop().unwrap();
    assert!(!result.contains("rror"), "{result}");
    assert!(dir
        .path()
        .join("vfs/files/repos/demo/src/module-14/file-299.ts")
        .exists());
    within("close", agent.close()).await.unwrap();
}

/// Denying the folder card stops the clone with nothing written and no further card.
#[tokio::test(flavor = "multi_thread")]
async fn denying_the_folder_stops_the_clone() {
    let server = GitServer::start();
    let dir = tempfile::tempdir().unwrap();
    let calls = [
        json!({"op": "clone", "dir": "/files/repos/demo", "args": {"url": format!("{REMOTE}/demo.git")}}),
    ];
    let (agent, _model) = folder_agent(dir.path(), &server, &calls).await;

    assert_eq!(submit(&agent, 0).await, SubmitOutcome::Parked);
    answer_the_card(&agent, ApprovalAnswer::Deny(GrantScope::Once)).await;

    let pending = agent.approvals().pending().unwrap();
    assert!(pending.is_empty(), "{pending:?}");
    assert!(!dir.path().join("vfs/files/repos").exists());
    within("close", agent.close()).await.unwrap();
}

/// A clone that fails after the folder was allowed removes what it made without another card.
#[tokio::test(flavor = "multi_thread")]
async fn a_failed_clone_cleans_up_without_asking_again() {
    let server = GitServer::start();
    let dir = tempfile::tempdir().unwrap();
    let empty = dir.path().join("vfs/files/empty");
    let clone =
        |to: &str| json!({"op": "clone", "dir": to, "args": {"url": format!("{REMOTE}/none.git")}});
    let calls = [clone("/files/repos/demo"), clone("/files/empty")];
    let (agent, _model) = folder_agent(dir.path(), &server, &calls).await;
    std::fs::create_dir_all(&empty).unwrap();

    for n in 0..2 {
        assert_eq!(submit(&agent, n).await, SubmitOutcome::Parked, "{n}");
        answer_the_card(&agent, ApprovalAnswer::Allow(GrantScope::Once)).await;
        let pending = agent.approvals().pending().unwrap();
        assert!(pending.is_empty(), "{n}: {pending:?}");
        let result = tool_results(&agent).await.pop().unwrap();
        assert!(!result.contains("could not be removed"), "{result}");
    }
    assert!(!dir.path().join("vfs/files/repos/demo").exists());
    assert_eq!(std::fs::read_dir(&empty).unwrap().count(), 0);
    within("close", agent.close()).await.unwrap();
}

/// Indexing a pack is pure JavaScript with no I/O, so it pauses to stay within the runtime's CPU slice.
#[tokio::test(flavor = "multi_thread")]
async fn a_clone_whose_indexing_outlasts_the_cpu_slice_completes() {
    let server = GitServer::start_large();
    let dir = tempfile::tempdir().unwrap();
    let url = format!("{REMOTE}/demo.git");
    let call = json!({"op": "clone", "dir": "/files/repos/demo", "args": {"url": url, "noCheckout": true}});
    let code = format!("text(JSON.stringify(await tools.git({call})));");
    let model = ScriptedServer::start(vec![(
        "/v1/messages",
        vec![
            script(&tool_calls_sse(&[("codemode", json!({"code": code}))])),
            script(HELLO),
        ],
    )])
    .await;
    let mut cfg = test_config(dir.path(), &model.origin());
    cfg.origin_rewrites
        .push((REMOTE.into(), server.url.clone()));
    // Well under what indexing this pack takes, well over any one step between pauses.
    cfg.limits.cpu_slice = Duration::from_secs(1);
    let agent = within("start", Agent::start(cfg)).await.unwrap();
    common::set_origin(&agent.grants(), REMOTE, Mode::Allow, GrantScope::Always).unwrap();
    grant(&agent, Verb::Write, "/files");
    grant(&agent, Verb::Read, "/files");

    let cloned = step(&agent, 0).await;
    assert!(cloned.contains("Script completed"), "clone: {cloned}");
}

/// A pack whose tables take more memory than they may leaves room in the runtime's default heap for everything else it
/// holds, and a second clone waits for the first. A runtime that ran out of memory would be restarted, and the script
/// with it lost.
#[tokio::test(flavor = "multi_thread")]
async fn a_pack_of_many_objects_leaves_the_heap_room() {
    const OBJECTS: u64 = 1_500_000;
    let server = GitServer::start_largest(OBJECTS as usize);
    let dir = tempfile::tempdir().unwrap();
    let clone = |name: &str| {
        json!({"op": "clone", "dir": format!("/files/repos/{name}"),
            "args": {"url": format!("{REMOTE}/{name}.git"), "noCheckout": true}})
    };
    let code = format!(
        "const done = [];
        const clone = async (name, call) => done.push([name, await tools.git(call)]);
        await Promise.all([clone('largest', {}), clone('demo', {})]);
        text(JSON.stringify(done));",
        clone("largest"),
        clone("demo")
    );
    let model = ScriptedServer::start(vec![(
        "/v1/messages",
        vec![
            script(&tool_calls_sse(&[("codemode", json!({"code": code}))])),
            script(HELLO),
        ],
    )])
    .await;
    let mut cfg = test_config(dir.path(), &model.origin());
    cfg.origin_rewrites
        .push((REMOTE.into(), server.url.clone()));
    let agent = within("start", Agent::start(cfg)).await.unwrap();
    common::set_origin(&agent.grants(), REMOTE, Mode::Allow, GrantScope::Always).unwrap();
    grant(&agent, Verb::Write, "/files");
    grant(&agent, Verb::Read, "/files");

    let cloned = step(&agent, 0).await;
    assert!(cloned.contains("Script completed"), "{cloned}");
    let (first, second) = (cloned.find("[\"largest"), cloned.find("[\"demo"));
    assert!(first.is_some() && first < second, "{cloned}");
    let packs = dir.path().join("vfs/files/repos/largest/.git/objects/pack");
    let mut names: Vec<_> = std::fs::read_dir(&packs)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    names.sort();
    assert_eq!(names.len(), 2, "{names:?}");
    // A version 2 index: 28 bytes an object, a table of 1,024, and 48 more.
    let index = std::fs::metadata(&names[0]).unwrap().len();
    assert_eq!(index, OBJECTS * 28 + 1024 + 48);
    within("close", agent.close()).await.unwrap();
}

/// An agent in a runtime process of its own whose model makes one `git` call a turn, each allowed, in `/files/repos/r`.
/// Its heap is the default one.
struct Rig {
    agent: Arc<Agent>,
    /// The process of the runtime. Another one means that it was restarted.
    pid: u32,
    conversation: String,
    turn: usize,
    /// How long a call may take.
    longest: Duration,
    _model: ScriptedServer,
}

const REPO: &str = "/files/repos/r";

/// Asserts that `text` is the result of a call that succeeded. The result of a push names an `error` in any case.
fn assert_good(what: &str, text: &str) {
    let good = if what.starts_with("push") {
        text.contains(r#""ok":true"#)
    } else {
        !text.contains("rror") && !text.contains("PiDroid c")
    };
    assert!(good, "{what}: {text}");
}

impl Rig {
    async fn start(data: &Path, server: &GitServer, calls: &[Value], slice: Duration) -> Rig {
        Self::with(data, server, calls, slice, false).await
    }

    /// [`Rig::start`] where a script makes each call.
    async fn with_scripts(
        data: &Path,
        server: &GitServer,
        calls: &[Value],
        slice: Duration,
    ) -> Rig {
        Self::with(data, server, calls, slice, true).await
    }

    async fn with(
        data: &Path,
        server: &GitServer,
        calls: &[Value],
        slice: Duration,
        by_script: bool,
    ) -> Rig {
        let mut scripts = vec![
            script(&tool_call_sse(
                "tool_search",
                &json!({"query": "isomorphic-git"}),
            )),
            script(HELLO),
        ];
        for call in calls {
            // A list is calls that run at once.
            let at_once: Vec<(&str, Value)> = match call {
                Value::Array(calls) => calls.clone(),
                call => vec![call.clone()],
            }
            .into_iter()
            .map(|mut call| {
                if call.get("dir").is_none() {
                    call["dir"] = REPO.into();
                }
                if by_script {
                    let code = format!("text(JSON.stringify(await tools.git({call})));");
                    ("codemode", json!({ "code": code }))
                } else {
                    ("git", call)
                }
            })
            .collect();
            scripts.push(script(&tool_calls_sse(&at_once)));
            scripts.push(script(HELLO));
        }
        // For what another conversation asks meanwhile.
        scripts.extend((0..4).map(|_| script(HELLO)));
        let model = ScriptedServer::start(vec![("/v1/messages", scripts)]).await;
        let mut cfg = test_config(data, &model.origin());
        cfg.origin_rewrites
            .push((REMOTE.into(), server.url.clone()));
        cfg.limits.cpu_slice = slice;
        let factory = Arc::new(RemoteFactory::new(Arc::new(
            DesktopSpawner::beside_current_exe(),
        )));
        cfg.runtime_factory = factory.clone();
        let agent = Arc::new(within("start", Agent::start(cfg)).await.unwrap());
        common::set_origin(&agent.grants(), REMOTE, Mode::Allow, GrantScope::Always).unwrap();
        grant(&agent, Verb::Write, "/files");
        grant(&agent, Verb::Read, "/files");
        let conversation = within("create", agent.create_conversation(None))
            .await
            .unwrap();
        within("select", agent.select_conversation(&conversation))
            .await
            .unwrap();
        let mut rig = Rig {
            agent,
            pid: factory.last_pid().unwrap(),
            conversation,
            turn: 0,
            longest: Duration::from_secs(900),
            _model: model,
        };
        rig.next().await;
        rig
    }

    /// Makes the model's next call, and gives its result and how long it took.
    async fn next(&mut self) -> (String, Duration) {
        self.turn += 1;
        let before = tool_results(&self.agent).await.len();
        let started = Instant::now();
        let request = format!("t{}", self.turn);
        let turn = self.agent.submit("go", &request, Some(&self.conversation));
        let outcome = tokio::time::timeout(self.longest, turn)
            .await
            .expect("a turn ends");
        assert!(
            matches!(outcome, Ok(SubmitOutcome::Answered)),
            "{outcome:?}"
        );
        let took = started.elapsed();
        self.assert_not_restarted();
        let results = tool_results(&self.agent).await;
        assert!(results.len() > before, "no result");
        (results.last().unwrap().clone(), took)
    }

    /// [`Rig::next`] of a call that has to succeed.
    async fn ok(&mut self, what: &str) -> Duration {
        let (text, took) = self.next().await;
        assert_good(what, &text);
        println!("{what}: {took:.1?}, peak {} MiB", self.peak() >> 20);
        took
    }

    async fn close(self) {
        let Ok(agent) = Arc::try_unwrap(self.agent) else {
            panic!("the agent is still in use");
        };
        within("close", agent.close()).await.unwrap();
    }

    fn assert_not_restarted(&self) {
        assert!(
            Path::new(&format!("/proc/{}", self.pid)).exists(),
            "the runtime was restarted"
        );
    }

    /// The most memory the runtime's process has had, in bytes.
    fn peak(&self) -> u64 {
        let status = std::fs::read_to_string(format!("/proc/{}/status", self.pid)).unwrap();
        let line = status.lines().find(|l| l.starts_with("VmHWM:")).unwrap();
        let kib: u64 = line.split_whitespace().nth(1).unwrap().parse().unwrap();
        kib << 10
    }
}

/// A clone of all of the history of a repository that is served as one pack.
fn whole_clone_of(name: &str) -> Value {
    json!({"op": "clone", "args": {"url": format!("{REMOTE}/{name}.git"), "depth": 0, "noCheckout": true}})
}

fn clone_of(branch: &str) -> Value {
    json!({"op": "clone", "args": {"url": format!("{REMOTE}/demo.git"), "ref": branch}})
}

const SLICE: Duration = Duration::from_secs(2);
/// A quarter of the default CPU slice, as a slow phone has.
const SHORT_SLICE: Duration = Duration::from_millis(500);

/// What real git says of the work tree at `dir`.
fn real_git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args(["-c", "safe.directory=*", "-c", "core.fileMode=false"])
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

async fn clones_many(files: usize) {
    let server = GitServer::with_args(&[&format!("files={files}")]);
    let dir = tempfile::tempdir().unwrap();
    let mut rig = Rig::start(dir.path(), &server, &[clone_of("many")], SLICE).await;
    rig.ok(&format!("clone of {files} files")).await;
    assert!(rig.peak() < 200 << 20, "{} MiB", rig.peak() >> 20);
    let repo = dir.path().join("vfs/files/repos/r");
    assert_eq!(real_git(&repo, &["ls-files"]).lines().count(), files);
    assert_eq!(real_git(&repo, &["status", "--porcelain"]), "");
    rig.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn clones_100_000_files() {
    clones_many(100_000).await;
}

/// Takes minutes: for a release.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn clones_500_000_files() {
    clones_many(500_000).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn clones_a_file_of_300_mb() {
    let server = GitServer::with_args(&["film"]);
    let dir = tempfile::tempdir().unwrap();
    let mut rig = Rig::start(dir.path(), &server, &[clone_of("film")], SLICE).await;
    rig.ok("clone of a 300 MB file").await;
    assert!(rig.peak() < 150 << 20, "{} MiB", rig.peak() >> 20);
    let repo = dir.path().join("vfs/files/repos/r");
    assert_eq!(real_git(&repo, &["status", "--porcelain"]), "");
    assert_eq!(
        std::fs::metadata(repo.join("media/film.bin"))
            .unwrap()
            .len(),
        300_000_000
    );
    rig.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn clones_with_a_quarter_of_the_cpu_slice() {
    let hostile = json!({"op": "clone", "args": {"url": format!("{REMOTE}/hostile.git")}});
    for (args, call) in [("files=20000", clone_of("many")), ("hostile", hostile)] {
        let server = GitServer::with_args(&[args]);
        let dir = tempfile::tempdir().unwrap();
        let mut rig = Rig::start(dir.path(), &server, &[call], SHORT_SLICE).await;
        rig.ok(args).await;
        rig.close().await;
    }
}

/// The memory a clone takes does not grow with the number of objects.
#[tokio::test(flavor = "multi_thread")]
async fn clones_three_million_objects() {
    let server = GitServer::start_largest(3_000_000);
    let dir = tempfile::tempdir().unwrap();
    let call = whole_clone_of("largest");
    let mut rig = Rig::start(dir.path(), &server, &[call], SHORT_SLICE).await;
    rig.ok("clone of 3,000,000 objects").await;
    assert!(rig.peak() < 230 << 20, "{} MiB", rig.peak() >> 20);
    let packs = dir.path().join("vfs/files/repos/r/.git/objects/pack");
    let names: Vec<_> = std::fs::read_dir(&packs)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(names.len(), 2, "{names:?}");
    rig.close().await;
}

/// The whole history of a real repository: a bare one with one pack, at `PIDROID_GIT_HISTORY`. It prints the time of
/// each phase, the most memory and the most storage used, and real git checks what was stored. An index beside the pack
/// that is served has to be the same as the one made here.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn clones_a_real_history() {
    let Some(bare) = std::env::var_os("PIDROID_GIT_HISTORY") else {
        eprintln!("skipped: PIDROID_GIT_HISTORY is not set");
        return;
    };
    let server = GitServer::with_args(&[&format!("history={}", bare.to_str().unwrap())]);
    let base = std::env::var_os("PIDROID_GIT_DATA").map_or_else(std::env::temp_dir, PathBuf::from);
    let dir = tempfile::tempdir_in(base).unwrap();
    let mut clone = whole_clone_of("history");
    clone["args"]["noCheckout"] = false.into();
    let calls = [
        clone,
        json!({"op": "log", "args": {"depth": 5}}),
        json!({"op": "statusMatrix"}),
    ];
    let mut rig = Rig::start(dir.path(), &server, &calls, SLICE).await;
    rig.longest = Duration::from_secs(6 * 3600);
    let repo = dir.path().join("vfs/files/repos/r");
    let packs = repo.join(".git/objects/pack");
    let watch = tokio::spawn(async move {
        let started = Instant::now();
        let mut most = 0;
        let mut names = std::collections::BTreeSet::new();
        loop {
            let mut size = 0;
            for e in std::fs::read_dir(&packs).into_iter().flatten().flatten() {
                size += e.metadata().map_or(0, |m| m.len());
                let name = e.file_name().into_string().unwrap();
                let kind = name.split('_').nth(1).unwrap_or(&name).to_string();
                if names.insert(kind.clone()) {
                    println!("{kind} after {:.0?}", started.elapsed());
                }
            }
            if size > most {
                most = size;
                println!("{} MB after {:.0?}", most / 1_000_000, started.elapsed());
            }
            tokio::time::sleep(Duration::from_secs(5)).await;
        }
    });
    rig.ok("clone of the whole history").await;
    watch.abort();
    let (log, took) = rig.next().await;
    assert!(log.contains(r#""oid""#), "{log:.500}");
    println!("log: {took:.1?}");
    rig.ok("status").await;
    assert_eq!(real_git(&repo, &["status", "--porcelain"]), "");
    real_git(&repo, &["fsck", "--connectivity-only"]);
    let index = |dir: &Path| {
        let names = std::fs::read_dir(dir).unwrap();
        names
            .map(|e| e.unwrap().path())
            .find(|p| p.extension().is_some_and(|e| e == "idx"))
    };
    if let Some(theirs) = index(&Path::new(&bare).join("objects/pack")) {
        let ours = index(&repo.join(".git/objects/pack")).unwrap();
        assert!(std::fs::read(ours).unwrap() == std::fs::read(theirs).unwrap());
        println!("the index is git's");
    }
    rig.close().await;
}

/// What a hostile server sends is refused with a plain message, before it fills the heap or the storage: the runtime
/// goes on, and nothing is left.
#[tokio::test(flavor = "multi_thread")]
async fn hostile_repositories_are_refused() {
    let url = format!("{REMOTE}/attack.git");
    let clone = json!({"op": "clone", "args": {"url": url}});
    for (kind, want) in [
        ("deep", "a path longer than 4,096 bytes"),
        ("long-index", "a path longer than 4,096 bytes"),
        ("endless-lines", "more than 8 MB before the files"),
        ("large-delta", "over 2 GB"),
    ] {
        let server = GitServer::with_args(&[&format!("attack={kind}")]);
        let dir = tempfile::tempdir().unwrap();
        let mut rig = Rig::start(
            dir.path(),
            &server,
            std::slice::from_ref(&clone),
            SHORT_SLICE,
        )
        .await;
        let (text, took) = rig.next().await;
        println!("{kind}: {took:.1?}, peak {} MiB", rig.peak() >> 20);
        assert!(text.contains(want), "{kind}: {text}");
        assert!(!dir.path().join("vfs/files/repos/r").exists(), "{kind}");
        rig.close().await;
    }
}

/// Has git rewrite line endings in `repo`, which leaves its whole-tree commands to isomorphic-git.
fn rewrite_line_endings(repo: &Path) {
    real_git(repo, &["config", "core.autocrlf", "input"]);
}

/// The commands that isomorphic-git runs refuse a commit with too many files, whatever the index has.
#[tokio::test(flavor = "multi_thread")]
async fn isomorphic_gits_commands_refuse_a_large_commit() {
    let many =
        |op: &str| json!({"op": op, "args": {"url": format!("{REMOTE}/demo.git"), "ref": "many"}});
    let mut fetch = many("fetch");
    fetch["args"]["singleBranch"] = true.into();
    let mut bare = many("clone");
    bare["args"]["noCheckout"] = true.into();
    let refused = "This repository has more than 10,000 files. That is too large for git ";
    let server = GitServer::with_args(&["files=20000"]);
    let from_small = [
        clone_of("main"),
        fetch,
        json!({"op": "checkout", "args": {"ref": "refs/remotes/origin/many"}}),
        json!({"op": "abortMerge", "args": {"commit": "refs/remotes/origin/many"}}),
    ];
    let from_none = [
        bare,
        json!({"op": "checkout", "args": {"ref": "many"}}),
        many("pull"),
        json!({"op": "stash", "args": {"op": "push"}}),
    ];
    for (calls, good) in [(&from_small[..], 2), (&from_none[..], 1)] {
        let dir = tempfile::tempdir().unwrap();
        let mut rig = Rig::start(dir.path(), &server, calls, SHORT_SLICE).await;
        for (i, call) in calls.iter().enumerate() {
            if i < good {
                rig.ok("clone or fetch").await;
                rewrite_line_endings(&dir.path().join("vfs/files/repos/r"));
            } else {
                let (text, _) = rig.next().await;
                assert!(text.contains(refused), "{call}: {text}");
            }
        }
        rig.close().await;
    }
}

/// The longest paths that storage takes, among 9,000 files.
#[tokio::test(flavor = "multi_thread")]
async fn whole_tree_commands_on_very_long_paths() {
    let server = GitServer::with_args(&["attack=long-paths"]);
    let dir = tempfile::tempdir().unwrap();
    let url = format!("{REMOTE}/attack.git");
    let calls = [
        json!({"op": "clone", "args": {"url": url, "noCheckout": true}}),
        json!({"op": "checkout", "args": {"ref": "main", "force": true}}),
        json!({"op": "statusMatrix"}),
        json!({"op": "abortMerge"}),
    ];
    let mut rig = Rig::start(dir.path(), &server, &calls, SHORT_SLICE).await;
    for call in &calls {
        rig.ok(call["op"].as_str().unwrap()).await;
    }
    let repo = dir.path().join("vfs/files/repos/r");
    assert_eq!(real_git(&repo, &["status", "--porcelain"]), "");
    assert!(rig.peak() < WHOLE_TREE_PEAK, "{} MiB", rig.peak() >> 20);
    rig.close().await;
}

/// The path of the file number `i` of the fixture's branch `many`.
fn many_path(i: usize) -> String {
    let d = i / 20;
    format!("src/d{}/e{}/file{i}.txt", d / 40, d % 40)
}

/// Clones, and then changes, adds, commits, removes and pushes a few files among `files`, with a slow phone's CPU slice.
async fn a_few_files_among(files: usize) {
    let server = GitServer::with_args(&[&format!("files={files}")]);
    let dir = tempfile::tempdir().unwrap();
    let three = [many_path(1), many_path(files / 2), many_path(files - 1)];
    let calls = [
        clone_of("many"),
        json!({"op": "status", "args": {"filepath": three[0]}}),
        json!({"op": "add", "args": {"filepath": three}}),
        json!({"op": "commit", "args": {"message": "three"}}),
        json!({"op": "remove", "args": {"filepath": three[0]}}),
        json!({"op": "commit", "args": {"message": "removed"}}),
        json!({"op": "add", "args": {"filepath": "."}}),
        json!({"op": "commit", "args": {"message": "all"}}),
        push("many"),
    ];
    let mut rig = Rig::start(dir.path(), &server, &calls, SHORT_SLICE).await;
    let repo = dir.path().join("vfs/files/repos/r");
    let change = |text: &str| {
        for file in &three {
            std::fs::write(repo.join(file), text).unwrap();
        }
    };
    rig.ok(&format!("clone of {files} files")).await;
    change("changed");
    for what in [
        "status",
        "add of three",
        "commit of three",
        "remove",
        "commit",
    ] {
        let took = rig.ok(what).await;
        assert!(
            files > 100_000 || took < Duration::from_secs(10),
            "{what}: {took:?}"
        );
    }
    change("again");
    rig.ok("add .").await;
    rig.ok("commit").await;
    let took = rig.ok("push").await;
    assert!(
        files > 100_000 || took < Duration::from_secs(10),
        "{took:?}"
    );
    assert_pushed(&server, &repo, "many");
    assert_eq!(real_git(&repo, &["status", "--porcelain"]), "");
    let changed = real_git(&repo, &["diff", "--name-only", "HEAD~3", "HEAD"]);
    assert_eq!(changed.lines().count(), 3, "{changed}");
    assert_eq!(real_git(&repo, &["ls-files"]).lines().count(), files);
    real_git(&repo, &["fsck", "--strict"]);
    rig.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_few_files_in_a_huge_repository() {
    a_few_files_among(100_000).await;
}

/// Takes minutes: for a release.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn a_few_files_among_500_000() {
    a_few_files_among(500_000).await;
}

/// The most memory a command over a whole tree may take: the runtime's own and that of one folder's listing.
const WHOLE_TREE_PEAK: u64 = 230 << 20;

/// The status of many files, `per` of them in each folder, with a slow phone's CPU slice.
async fn status_of_many(files: usize, per: usize) {
    let server = GitServer::with_args(&[]);
    let dir = tempfile::tempdir().unwrap();
    let calls = [
        json!({"op": "statusMatrix"}),
        json!({"op": "statusMatrix"}),
        json!({"op": "resetIndex", "args": {"filepath": "."}}),
        json!({"op": "listFiles"}),
    ];
    let mut rig = Rig::start(dir.path(), &server, &calls, SHORT_SLICE).await;
    let repo = dir.path().join("vfs/files/repos/r");
    make_repo(&repo, files, per);
    real_git(&repo, &["reset", "-q", "--hard"]);
    println!("{files} files, {per} to a folder");
    // Real git's times are finer than PiDroid's, so each file is read once.
    let (text, took) = rig.next().await;
    println!(
        "status with every file read: {took:.1?}, peak {} MiB",
        rig.peak() >> 20
    );
    assert!(text.contains("files checked, none changed. []"), "{text}");
    let changed = [made_path(1, per), made_path(files - 1, per)];
    for file in &changed {
        std::fs::write(repo.join(file), "changed").unwrap();
    }
    std::fs::write(repo.join("new"), "new").unwrap();
    let (text, took) = rig.next().await;
    println!("status: {took:.1?}, peak {} MiB", rig.peak() >> 20);
    assert!(text.contains(", 3 changed. ["), "{text}");
    for file in &changed {
        assert!(text.contains(&format!(r#"["{file}",1,2,1]"#)), "{text}");
    }
    rig.ok("resetIndex").await;
    rig.ok("listFiles").await;
    assert_eq!(real_git(&repo, &["diff", "--cached", "--name-only"]), "");
    assert!(rig.peak() < WHOLE_TREE_PEAK, "{} MiB", rig.peak() >> 20);
    rig.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn status_of_100_000_files() {
    status_of_many(100_000, 100_000).await;
    status_of_many(100_000, 20).await;
}

/// Commits a change of every tenth of the `files` files, and one more file, on top of what is checked out in the
/// repository of [`make_repo`].
fn change_many(repo: &Path, files: usize, per: usize, text: &str) {
    for i in (0..files).step_by(10) {
        std::fs::write(repo.join(made_path(i, per)), format!("{text} {i}")).unwrap();
    }
    std::fs::write(repo.join(text), text).unwrap();
    real_git(repo, &["add", "-A"]);
    commit(repo, text);
}

fn commit(repo: &Path, message: &str) {
    let who = ["-c", "user.name=T", "-c", "user.email=t@example.com"];
    real_git(repo, &[&who[..], &["commit", "-qm", message]].concat());
}

/// Gives each file in `repo` a time that real git and PiDroid store alike, and puts it in the index: files that a clone
/// wrote have such times, and those of real git are read once more to compare them.
fn whole_times(repo: &Path, files: usize, per: usize) {
    let then = std::time::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    for i in 0..files {
        let file = std::fs::File::options()
            .write(true)
            .open(repo.join(made_path(i, per)))
            .unwrap();
        file.set_modified(then).unwrap();
    }
    real_git(repo, &["update-index", "-q", "--refresh"]);
}

/// Checkouts and pulls among many files, `per` of them in each folder, with a slow phone's CPU slice. `every` has all of
/// them removed and written too.
async fn switch_and_pull_many(files: usize, per: usize, every: bool) {
    let server = GitServer::with_args(&[]);
    let dir = tempfile::tempdir().unwrap();
    let pull = json!({"op": "pull", "args": {"url": format!("{REMOTE}/demo.git"), "ref": "main"}});
    let mut steps = vec![
        ("checkout of a tenth", "next"),
        ("checkout of a tenth back", "main"),
    ];
    if every {
        steps.push(("checkout that removes all", "small"));
        steps.push(("checkout that writes all", "main"));
    }
    let mut calls: Vec<Value> = steps
        .iter()
        .map(|(_, to)| json!({"op": "checkout", "args": {"ref": to}}))
        .collect();
    calls.extend([pull.clone(), pull]);
    let mut rig = Rig::start(dir.path(), &server, &calls, SHORT_SLICE).await;
    let repo = dir.path().join("vfs/files/repos/r");
    make_repo(&repo, files, per);
    real_git(&repo, &["reset", "-q", "--hard"]);
    real_git(&repo, &["checkout", "-q", "-b", "next"]);
    change_many(&repo, files, per, "next");
    // The server's `main` is ahead of the one here.
    change_many(&repo, files, per, "pulled");
    let url = format!("{}/demo.git", server.url);
    real_git(&repo, &["push", "-q", "-f", &url, "next:refs/heads/main"]);
    let ahead = real_git(&repo, &["rev-parse", "next"]);
    real_git(&repo, &["reset", "-q", "--hard", "HEAD~1"]);
    real_git(&repo, &["checkout", "-q", "--orphan", "small"]);
    real_git(&repo, &["rm", "-rqf", "."]);
    std::fs::write(repo.join("small"), "small").unwrap();
    real_git(&repo, &["add", "small"]);
    commit(&repo, "small");
    real_git(&repo, &["checkout", "-q", "main"]);
    whole_times(&repo, files, per);
    println!("{files} files, {per} to a folder");
    let clean = |branch: &str| {
        assert_eq!(real_git(&repo, &["status", "--porcelain"]), "");
        assert_eq!(
            real_git(&repo, &["rev-parse", "HEAD"]),
            real_git(&repo, &["rev-parse", branch])
        );
    };
    for (what, branch) in steps {
        rig.ok(what).await;
        clean(branch);
    }
    rig.ok("pull of a tenth").await;
    clean("main");
    assert_eq!(real_git(&repo, &["rev-parse", "main"]), ahead);
    rig.ok("pull of nothing").await;
    clean("main");
    assert!(rig.peak() < WHOLE_TREE_PEAK, "{} MiB", rig.peak() >> 20);
    rig.close().await;
}

/// A text near all limits of a merge (`merge.ts`) at once. isomorphic-git merges it in one call with no pause, so the
/// CPU slice is 1 s: half the default, and more than twice what the call takes.
#[tokio::test(flavor = "multi_thread")]
async fn merges_the_largest_text_it_takes() {
    let server = GitServer::with_args(&[]);
    let dir = tempfile::tempdir().unwrap();
    let calls = [json!({"op": "merge", "args": {"theirs": "other"}})];
    // diff3 merges a file in one step, which takes 0.3 to 0.4 s of CPU for this one in a cloud container. That is too
    // near `SHORT_SLICE` for a loaded or slower machine, so this has half of the default slice.
    let mut rig = Rig::start(dir.path(), &server, &calls, SLICE / 2).await;
    let repo = dir.path().join("vfs/files/repos/r");
    std::fs::create_dir_all(&repo).unwrap();
    real_git(&repo, &["init", "-q", "--initial-branch=main"]);
    // 19,900 lines of 100 bytes, of which each side changes 249 others.
    let text = |changed: usize| -> String {
        (0..19_900)
            .map(|i| {
                let side = if i % 80 == changed { "changed" } else { "line" };
                format!("{:x<99}\n", format!("{side} {i} "))
            })
            .collect()
    };
    let put = |changed: usize, message: &str| {
        std::fs::write(repo.join("text"), text(changed)).unwrap();
        real_git(&repo, &["add", "text"]);
        commit(&repo, message);
    };
    put(100, "base");
    real_git(&repo, &["checkout", "-q", "-b", "other"]);
    put(1, "theirs");
    real_git(&repo, &["checkout", "-q", "main"]);
    put(40, "ours");
    let (text, took) = rig.next().await;
    println!("merge of 2 MB: {took:.1?}, peak {} MiB", rig.peak() >> 20);
    assert!(text.contains("mergeCommit"), "{text}");
    let merged = std::fs::read_to_string(repo.join("text")).unwrap();
    assert_eq!(
        merged.lines().filter(|l| l.starts_with("changed")).count(),
        498
    );
    assert_eq!(real_git(&repo, &["status", "--porcelain"]), "");
    rig.close().await;
}

/// Merges `main` and `other`, which changed the files `ours` and `theirs` of `base`, with a slow phone's CPU slice, and
/// gives what the merge said and the repository's folder, which lasts as long as the first value.
async fn merge_of(
    base: &[(&str, String)],
    ours: &[(&str, String)],
    theirs: &[(&str, String)],
    args: Value,
) -> (tempfile::TempDir, String, PathBuf) {
    let server = GitServer::with_args(&[]);
    let dir = tempfile::tempdir().unwrap();
    let calls = [json!({"op": "merge", "args": args})];
    let mut rig = Rig::start(dir.path(), &server, &calls, SHORT_SLICE).await;
    let repo = dir.path().join("vfs/files/repos/r");
    std::fs::create_dir_all(&repo).unwrap();
    real_git(&repo, &["init", "-q", "--initial-branch=main"]);
    let put = |files: &[(&str, String)], message: &str| {
        for (name, text) in files {
            std::fs::write(repo.join(name), text).unwrap();
        }
        real_git(&repo, &["add", "-A"]);
        commit(&repo, message);
    };
    put(base, "base");
    real_git(&repo, &["checkout", "-q", "-b", "other"]);
    put(theirs, "theirs");
    real_git(&repo, &["checkout", "-q", "main"]);
    put(ours, "ours");
    let (text, took) = rig.next().await;
    println!("merge: {took:.1?}, peak {} MiB", rig.peak() >> 20);
    rig.close().await;
    (dir, text, repo)
}

/// `count` lines, of which those that `changed` picks have `side` for their first word.
fn numbered(count: usize, side: &str, changed: impl Fn(usize) -> bool) -> String {
    (0..count)
        .map(|i| format!("{} {i}\n", if changed(i) { side } else { "line" }))
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn merges_a_short_file_with_many_lines_replaced() {
    let none = |_| false;
    let (_dir, text, repo) = merge_of(
        &[("text", numbered(1000, "", none))],
        &[("text", numbered(1000, "ours", |i| i < 400))],
        &[("text", numbered(1000, "theirs", |i| i == 900))],
        json!({"theirs": "other"}),
    )
    .await;
    assert!(text.contains("mergeCommit"), "{text}");
    let merged = std::fs::read_to_string(repo.join("text")).unwrap();
    assert_eq!(
        merged,
        numbered(1000, "ours", |i| i < 400).replace("line 900\n", "theirs 900\n")
    );
    assert_eq!(real_git(&repo, &["status", "--porcelain"]), "");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_merge_names_the_files_that_hold_only_our_version() {
    let data = |side: &str| format!("\0{side}");
    let (_dir, text, repo) = merge_of(
        &[("data", data("base")), ("text", "a\n".into())],
        &[("data", data("ours")), ("text", "b\n".into())],
        &[("data", data("theirs")), ("text", "c\n".into())],
        json!({"theirs": "other", "abortOnConflict": false}),
    )
    .await;
    let theirs = real_git(&repo, &["rev-parse", "other"]);
    let said = format!(
        "hold only our version, with no conflict markers: data. Their version of each is in {}",
        theirs.trim()
    );
    assert!(text.contains(&said), "{text}");
    assert_eq!(std::fs::read(repo.join("data")).unwrap(), b"\0ours");
}

/// Merges among many files, `per` of them in each folder, with a slow phone's CPU slice.
async fn merge_and_abort_many(files: usize, per: usize) {
    let server = GitServer::with_args(&[]);
    let dir = tempfile::tempdir().unwrap();
    let conflicted = json!({"op": "merge", "args": {"theirs": "other", "abortOnConflict": false}});
    let mut calls = [
        json!({"op": "merge", "args": {"theirs": "clean"}}),
        json!({"op": "cherryPick", "args": {}}),
        json!({"op": "merge", "args": {"theirs": "other"}}),
        conflicted,
        json!({"op": "abortMerge"}),
    ];
    let repo = dir.path().join("vfs/files/repos/r");
    make_repo(&repo, files, per);
    real_git(&repo, &["reset", "-q", "--hard"]);
    let branch = |name: &str, change: &dyn Fn()| {
        real_git(&repo, &["checkout", "-q", "-b", name, "main"]);
        change();
        real_git(&repo, &["add", "-A"]);
        commit(&repo, name);
    };
    let write = |i: usize, text: &str| std::fs::write(repo.join(made_path(i, per)), text).unwrap();
    branch("clean", &|| {
        (0..files).step_by(10).for_each(|i| write(i, "theirs"))
    });
    branch("pick", &|| write(3, "picked"));
    branch("other", &|| {
        write(1, "theirs");
        (5..files).step_by(10).for_each(|i| write(i, "theirs"));
    });
    real_git(&repo, &["checkout", "-q", "main"]);
    write(1, "ours");
    real_git(&repo, &["add", "-A"]);
    commit(&repo, "ours");
    whole_times(&repo, files, per);
    calls[1]["args"]["oid"] = real_git(&repo, &["rev-parse", "pick"]).trim().into();
    let mut rig = Rig::start(dir.path(), &server, &calls, SHORT_SLICE).await;
    println!("{files} files, {per} to a folder");
    rig.ok("merge of a tenth").await;
    rig.ok("cherryPick of one file").await;
    assert_eq!(real_git(&repo, &["status", "--porcelain"]), "");
    let merged = real_git(&repo, &["rev-parse", "HEAD"]);
    for (what, changed) in [("refused", 0), ("written out", files / 10 + 1)] {
        let (text, took) = rig.next().await;
        println!(
            "merge with a conflict, {what}: {took:.1?}, peak {} MiB",
            rig.peak() >> 20
        );
        assert!(text.contains("Automatic merge failed"), "{text}");
        let status = real_git(&repo, &["status", "--porcelain"]);
        assert_eq!(status.lines().count(), changed);
    }
    let took = rig.ok("abortMerge").await;
    assert!(took < Duration::from_secs(120), "{took:?}");
    assert_eq!(real_git(&repo, &["status", "--porcelain"]), "");
    assert_eq!(real_git(&repo, &["rev-parse", "HEAD"]), merged);
    assert!(rig.peak() < WHOLE_TREE_PEAK, "{} MiB", rig.peak() >> 20);
    rig.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn merge_and_abort_100_000_files() {
    merge_and_abort_many(100_000, 100_000).await;
    merge_and_abort_many(100_000, 20).await;
}

/// Takes an hour in a debug build: for a release.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn whole_tree_commands_on_500_000_files() {
    status_of_many(500_000, 50).await;
    switch_and_pull_many(500_000, 50, true).await;
    merge_and_abort_many(500_000, 50).await;
}

/// A folder as wide as one listing holds, and one that is wider, which is refused and does not stop the runtime. A
/// listing is read in one step, which takes 0.7 s of the CPU slice for 200,000 files.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn whole_tree_commands_on_the_widest_folders() {
    for (files, fits) in [(200_000, true), (300_000, false)] {
        let server = GitServer::with_args(&[]);
        let dir = tempfile::tempdir().unwrap();
        let checkout = |to: &str| json!({"op": "checkout", "args": {"ref": to}});
        let calls = [
            json!({"op": "statusMatrix"}),
            checkout("next"),
            checkout("main"),
        ];
        let mut rig = Rig::start(dir.path(), &server, &calls, SLICE).await;
        let repo = dir.path().join("vfs/files/repos/r");
        make_repo(&repo, files, files);
        real_git(&repo, &["reset", "-q", "--hard"]);
        real_git(&repo, &["checkout", "-q", "-b", "next"]);
        std::fs::write(repo.join(made_path(5, files)), "next").unwrap();
        real_git(&repo, &["add", "-A"]);
        commit(&repo, "next");
        real_git(&repo, &["checkout", "-q", "main"]);
        whole_times(&repo, files, files);
        for call in &calls {
            let what = format!("{call} on a folder of {files} files");
            if fits {
                rig.ok(&what).await;
                continue;
            }
            let (text, took) = rig.next().await;
            println!("{what}: {took:.1?}, peak {} MiB: {text}", rig.peak() >> 20);
            assert!(text.contains("more than 200,000 files"), "{text}");
        }
        assert_eq!(real_git(&repo, &["status", "--porcelain"]), "");
        rig.close().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn switch_and_pull_100_000_files() {
    switch_and_pull_many(100_000, 100_000, false).await;
    switch_and_pull_many(100_000, 20, true).await;
}

/// The commands that isomorphic-git runs where line endings are rewritten, on as many files as they take and with a slow
/// phone's CPU slice.
#[tokio::test(flavor = "multi_thread")]
async fn isomorphic_gits_commands_on_the_most_files_they_take() {
    let server = GitServer::with_args(&["files=9999"]);
    let dir = tempfile::tempdir().unwrap();
    let file = many_path(5000);
    let mut to_many = push("other");
    to_many["args"]["remoteRef"] = "refs/heads/many".into();
    let calls = [
        clone_of("many"),
        json!({"op": "statusMatrix"}),
        json!({"op": "branch", "args": {"ref": "other", "checkout": true}}),
        json!({"op": "add", "args": {"filepath": file}}),
        json!({"op": "commit", "args": {"message": "other"}}),
        to_many,
        json!({"op": "checkout", "args": {"ref": "many"}}),
        json!({"op": "pull", "args": {"url": format!("{REMOTE}/demo.git"), "ref": "many"}}),
        json!({"op": "resetIndex", "args": {"filepath": file}}),
        json!({"op": "statusMatrix"}),
    ];
    let mut rig = Rig::start(dir.path(), &server, &calls, SHORT_SLICE).await;
    let repo = dir.path().join("vfs/files/repos/r");
    rig.ok("clone of 9,999 files").await;
    rig.ok("statusMatrix").await;
    rig.ok("branch").await;
    std::fs::write(repo.join(&file), "changed").unwrap();
    rig.ok("add").await;
    rig.ok("commit").await;
    rig.ok("push").await;
    rewrite_line_endings(&repo);
    rig.ok("checkout").await;
    assert_ne!(std::fs::read(repo.join(&file)).unwrap(), b"changed");
    rig.ok("pull").await;
    assert_eq!(std::fs::read(repo.join(&file)).unwrap(), b"changed");
    rig.ok("resetIndex").await;
    rig.ok("statusMatrix").await;
    assert_eq!(real_git(&repo, &["status", "--porcelain"]), "");
    rig.close().await;
}

/// The same with as many files in one folder as they take, and with one more. The rest works above that too.
#[tokio::test(flavor = "multi_thread")]
async fn isomorphic_gits_commands_on_the_widest_folder_they_take() {
    let refused = "The folder src/d0/e0 has more than 3,000 files.";
    let url = format!("{REMOTE}/demo.git");
    let file = "src/d0/e0/file1.txt";
    let mut calls = vec![
        clone_of("many"),
        json!({"op": "fetch", "args": {"url": url, "ref": "main", "singleBranch": true}}),
        json!({"op": "branch", "args": {"ref": "main", "object": "refs/remotes/origin/main"}}),
        json!({"op": "add", "args": {"filepath": file}}),
        json!({"op": "commit", "args": {"message": "one"}}),
        push("many"),
    ];
    let changes = calls.len();
    calls.push(json!({"op": "abortMerge"}));
    calls.push(json!({"op": "checkout", "args": {"ref": "main"}}));
    calls.push(json!({"op": "checkout", "args": {"ref": "many"}}));
    for files in [3000, 3001] {
        let server = GitServer::with_args(&[&format!("files={files}"), &format!("per={files}")]);
        let dir = tempfile::tempdir().unwrap();
        let mut rig = Rig::start(dir.path(), &server, &calls, SHORT_SLICE).await;
        let repo = dir.path().join("vfs/files/repos/r");
        for (i, call) in calls.iter().enumerate() {
            let op = call["op"].as_str().unwrap();
            if i == 3 {
                std::fs::write(repo.join(file), "changed").unwrap();
            }
            if i == changes {
                rewrite_line_endings(&repo);
            }
            if i < changes || files == 3000 {
                rig.ok(&format!("{op} with {files} files in one folder"))
                    .await;
            } else {
                let (text, _) = rig.next().await;
                assert!(text.contains(refused), "{call}: {text}");
            }
            if i + 1 == changes {
                assert_pushed(&server, &repo, "many");
            }
        }
        assert_eq!(real_git(&repo, &["status", "--porcelain"]), "");
        rig.close().await;
    }
}

fn push(branch: &str) -> Value {
    json!({"op": "push", "args": {"url": format!("{REMOTE}/demo.git"), "ref": branch}})
}

/// The server's `branch` is at the commit checked out in `repo`.
fn assert_pushed(server: &GitServer, repo: &Path, branch: &str) {
    let url = format!("{}/demo.git", server.url);
    let theirs = real_git(repo, &["ls-remote", &url, &format!("refs/heads/{branch}")]);
    let ours = real_git(repo, &["rev-parse", "HEAD"]);
    assert_eq!(theirs.split_whitespace().next(), Some(ours.trim()));
}

/// A file that does not compress. `a_few_files_in_a_huge_repository` pushes a small commit among many files.
#[tokio::test(flavor = "multi_thread")]
async fn pushes_with_a_quarter_of_the_cpu_slice() {
    let server = GitServer::with_args(&[]);
    let dir = tempfile::tempdir().unwrap();
    let calls = [
        clone_of("main"),
        json!({"op": "add", "args": {"filepath": "random.bin"}}),
        json!({"op": "commit", "args": {"message": "random"}}),
        push("main"),
    ];
    let mut rig = Rig::start(dir.path(), &server, &calls, SHORT_SLICE).await;
    let repo = dir.path().join("vfs/files/repos/r");
    rig.ok("clone").await;
    let mut bytes = vec![0; 20_000_000];
    getrandom::fill(&mut bytes).unwrap();
    std::fs::write(repo.join("random.bin"), bytes).unwrap();
    rig.ok("add of 20 MB").await;
    rig.ok("commit").await;
    rig.ok("push of 20 MB").await;
    assert_pushed(&server, &repo, "main");
    rig.close().await;
}

/// The pack is made as it is sent, so the runtime holds little of it.
#[tokio::test(flavor = "multi_thread")]
async fn a_100_mb_file_is_pushed() {
    let server = GitServer::with_args(&[]);
    let dir = tempfile::tempdir().unwrap();
    let calls = [
        clone_of("main"),
        json!({"op": "add", "args": {"filepath": "random.bin"}}),
        json!({"op": "commit", "args": {"message": "random"}}),
        push("main"),
    ];
    let mut rig = Rig::start(dir.path(), &server, &calls, SHORT_SLICE).await;
    let repo = dir.path().join("vfs/files/repos/r");
    rig.ok("clone").await;
    let mut bytes = vec![0; 100_000_000];
    getrandom::fill(&mut bytes).unwrap();
    std::fs::write(repo.join("random.bin"), bytes).unwrap();
    rig.ok("add of 100 MB").await;
    rig.ok("commit").await;
    rig.ok("push of 100 MB").await;
    assert!(rig.peak() < 128 << 20, "{} MiB", rig.peak() >> 20);
    assert_pushed(&server, &repo, "main");
    rig.close().await;
}

/// The path of the file number `i` that [`make_repo`] makes.
fn made_path(i: usize, per: usize) -> String {
    format!("d{}/f{i}", i / per)
}

/// Makes a repository at `repo` whose one commit has `files` small files, `per` to a folder.
fn make_repo(repo: &Path, files: usize, per: usize) {
    use std::io::Write;
    std::fs::create_dir_all(repo).unwrap();
    real_git(repo, &["init", "-q", "--initial-branch=main"]);
    let mut import = Command::new("git")
        .args(["fast-import", "--quiet"])
        .current_dir(repo)
        .stdin(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut to = std::io::BufWriter::new(import.stdin.take().unwrap());
    write!(
        to,
        "commit refs/heads/main\ncommitter T <t@example.com> 1 +0000\ndata 1\nm\n"
    )
    .unwrap();
    for i in 0..files {
        let text = format!("file {i}");
        let path = made_path(i, per);
        write!(to, "M 100644 inline {path}\ndata {}\n{text}\n", text.len()).unwrap();
    }
    to.flush().unwrap();
    drop(to);
    assert!(import.wait().unwrap().success());
}

/// The ids of a large push take room that a clone may need, so one of the two waits; a small one does not. Neither
/// needs more than the heap has.
#[tokio::test(flavor = "multi_thread")]
async fn a_clone_and_a_large_push_at_once() {
    let server = GitServer::with_args(&["files=100000"]);
    for files in [40_000, 60_000] {
        let dir = tempfile::tempdir().unwrap();
        let mut clone = clone_of("many");
        clone["dir"] = "/files/repos/cloned".into();
        let first = format!("first{files}");
        let mut send = push("main");
        send["args"]["remoteRef"] = format!("refs/heads/{first}").into();
        let calls = [json!([clone, send])];
        let mut rig = Rig::start(dir.path(), &server, &calls, SLICE).await;
        let repo = dir.path().join("vfs/files/repos/r");
        make_repo(&repo, files, 100);
        let (_, took) = rig.next().await;
        let results = tool_results(&rig.agent).await;
        // The one that ends first comes first.
        let (push, clone): (Vec<_>, Vec<_>) = results[results.len() - 2..]
            .iter()
            .partition(|text| text.contains(r#""refs":"#));
        assert_eq!((push.len(), clone.len()), (1, 1), "{push:?} {clone:?}");
        assert_good("push", push[0]);
        assert_good("clone", clone[0]);
        println!(
            "clone and push of {files} files: {took:.1?}, peak {} MiB",
            rig.peak() >> 20
        );
        assert_pushed(&server, &repo, &first);
        let cloned = dir.path().join("vfs/files/repos/cloned");
        assert_eq!(real_git(&cloned, &["status", "--porcelain"]), "");
        assert!(rig.peak() < 230 << 20, "{} MiB", rig.peak() >> 20);
        rig.close().await;
    }
}

/// A file system of its own, unmounted when dropped.
struct Tmpfs(PathBuf);

impl Tmpfs {
    /// `None` where one cannot be mounted.
    fn new(size: &str) -> Option<Tmpfs> {
        let at = tempfile::tempdir().unwrap().keep();
        let mounted = Command::new("mount")
            .args(["-t", "tmpfs", "-o", &format!("size={size}"), "tmpfs"])
            .arg(&at)
            .status()
            .is_ok_and(|s| s.success());
        mounted.then_some(Tmpfs(at))
    }
}

impl Drop for Tmpfs {
    fn drop(&mut self) {
        let _ = Command::new("umount").arg("-l").arg(&self.0).status();
        let _ = std::fs::remove_dir(&self.0);
    }
}

/// Storage fills during a clone while another conversation works: the clone's folder goes, and the other conversation
/// is answered and saved.
#[tokio::test(flavor = "multi_thread")]
async fn a_full_disk_leaves_nothing() {
    let Some(disk) = Tmpfs::new("288m") else {
        eprintln!("skipped: a tmpfs cannot be mounted here");
        return;
    };
    let server = GitServer::with_args(&["film"]);
    let mut rig = Rig::start(&disk.0, &server, &[clone_of("film")], SLICE).await;
    let other = within("create", rig.agent.create_conversation(None))
        .await
        .unwrap();
    let repo = disk.0.join("vfs/files/repos/r");
    let agent = rig.agent.clone();
    let meanwhile = async {
        while !repo.join(".git/objects/pack").exists() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        agent.submit("hello", "other", Some(&other)).await
    };
    let ((text, _), answered) = tokio::join!(rig.next(), meanwhile);
    assert!(text.contains("Your phone's storage is full. "), "{text}");
    assert!(text.contains(" had arrived."), "{text}");
    assert!(
        matches!(answered, Ok(SubmitOutcome::Answered)),
        "{answered:?}"
    );
    assert!(!repo.exists());
    within("select", agent.select_conversation(&other))
        .await
        .unwrap();
    drop(agent);
    rig.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn stop_ends_a_clone_in_each_phase() {
    let server = GitServer::with_args(&["files=60000"]);
    // What is there once a phase has started: receiving, checking out, and writing the index.
    for started in [".git/objects/pack", "src/d1", ".git/index.lock"] {
        let dir = tempfile::tempdir().unwrap();
        let rig = Rig::start(dir.path(), &server, &[clone_of("many")], SLICE).await;
        let repo = dir.path().join("vfs/files/repos/r");
        let turn = {
            let (agent, id) = (rig.agent.clone(), rig.conversation.clone());
            tokio::spawn(async move { agent.submit("go", "stopped", Some(&id)).await })
        };
        within(started, async {
            while !repo.join(started).exists() {
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        })
        .await;
        let at = Instant::now();
        within("stop", rig.agent.stop_turn(&rig.conversation))
            .await
            .unwrap();
        let _ = within("the turn", turn).await.unwrap();
        assert!(
            at.elapsed() < Duration::from_secs(2),
            "{started}: {:?}",
            at.elapsed()
        );
        rig.assert_not_restarted();
        assert!(!repo.exists(), "{started}");
        rig.close().await;
    }
}

/// A checkout stopped midway says what it did, in its own result and in that of a script that made it.
#[tokio::test(flavor = "multi_thread")]
async fn a_stopped_checkout_says_that_files_were_changed() {
    let server = GitServer::with_args(&["files=20000"]);
    let mut clone = clone_of("many");
    clone["args"]["noCheckout"] = true.into();
    for by_script in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let checkout = json!({"op": "checkout", "args": {"ref": "many"}});
        let mut rig = if by_script {
            Rig::with_scripts(dir.path(), &server, &[clone.clone(), checkout], SLICE).await
        } else {
            Rig::start(dir.path(), &server, &[clone.clone(), checkout], SLICE).await
        };
        rig.ok("clone").await;
        let repo = dir.path().join("vfs/files/repos/r");
        let turn = {
            let (agent, id) = (rig.agent.clone(), rig.conversation.clone());
            tokio::spawn(async move { agent.submit("go", "stopped", Some(&id)).await })
        };
        within("the first files", async {
            while !repo.join("src/d1").exists() {
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        })
        .await;
        within("stop", rig.agent.stop_turn(&rig.conversation))
            .await
            .unwrap();
        let _ = within("the turn", turn).await.unwrap();
        let results = tool_results(&rig.agent).await;
        let text = results.last().unwrap();
        assert!(
            text.contains(
                "Stopped. The branch has not moved, but some files were already changed. \
                 Run it again to finish, or check status."
            ),
            "script {by_script}: {text}"
        );
        rig.assert_not_restarted();
        rig.close().await;
    }
}

/// The binding of the `github-token` secret, as the `git` built-in declares it.
fn github_token_binding() -> pidroid_core::egress::SecretBinding {
    let pkg: serde_json::Value = serde_json::from_str(include_str!(
        "../../../runtime-js/src/builtins/git/package.json"
    ))
    .unwrap();
    let decls = pidroid_core::ext::parse_secrets(&pkg["pidroid"]["secrets"]).unwrap();
    decls[0].binding()
}
