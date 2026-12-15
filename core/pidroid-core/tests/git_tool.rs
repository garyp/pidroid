//! The `git` built-in in the real runtime: isomorphic-git over the VFS and the runtime's `fetch`, against a loopback
//! git smart-HTTP server (`tests/fixtures/git_server.mjs`: Node over `git http-backend`, a repository of 300 files).
//! The remote's address is `http://git.test`, rewritten to the loopback server (the SSRF filter refuses loopback).

mod common;

use common::{script, test_config, tool_call_sse, tool_calls_sse, tool_results, within};

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::time::Instant;

use pidroid_core::agent::{Agent, SubmitOutcome};
use pidroid_core::broker::capability::Mode;
use pidroid_core::broker::path::{self, Verb};
use pidroid_core::broker::GrantScope;
use serde_json::{json, Value};
use test_support::ScriptedServer;

const HELLO: &str = include_str!("fixtures/anthropic_hello.sse");
const REMOTE: &str = "http://git.test";

/// The Node fixture server, killed when dropped.
struct GitServer {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    url: String,
}

impl GitServer {
    fn start() -> GitServer {
        let script = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/git_server.mjs");
        let mut child = Command::new("node")
            .arg(script)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("node starts the git fixture server");
        let stdin = child.stdin.take().unwrap();
        let mut stdout = BufReader::new(child.stdout.take().unwrap());
        let mut line = String::new();
        let read = stdout.read_line(&mut line).unwrap();
        assert!(
            read > 0,
            "the git fixture server exited before it printed its URL (see its stderr above)"
        );
        let url = serde_json::from_str::<Value>(&line).unwrap()["url"]
            .as_str()
            .unwrap()
            .to_string();
        GitServer {
            child,
            stdin,
            stdout,
            url,
        }
    }

    /// The `authorization` header of every request the server has received so far, in order (`None` when absent).
    fn authorizations(&mut self) -> Vec<Option<String>> {
        writeln!(self.stdin, "requests").unwrap();
        self.stdin.flush().unwrap();
        let mut line = String::new();
        self.stdout.read_line(&mut line).unwrap();
        serde_json::from_str::<Vec<Value>>(&line)
            .expect("the fixture answers `requests` with a JSON line")
            .iter()
            .map(|h| h["authorization"].as_str().map(String::from))
            .collect()
    }
}

impl Drop for GitServer {
    fn drop(&mut self) {
        // The fixture removes its repositories when it exits; killing it leaves a temp folder at worst.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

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
    // The script prints the tool's result text (JSON) as a JSON string.
    assert!(pushed.contains(r#"\"ok\":true"#), "push: {pushed}");
    println!("git timing: clone {clone_ms} ms, push {push_ms} ms");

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
        .set(pidroid_core::secrets::github_binding(), "test-key")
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
    let agent = within("start", Agent::start(test_config(dir.path(), &model.origin())))
        .await
        .unwrap();
    let extensions = within("extensions", agent.debug_extensions()).await.unwrap();
    assert!(extensions.contains_key("tool-search"), "{extensions:?}");
    let found = step(&agent, 0).await;
    assert!(found.contains("- git:"), "{found}");
    within("close", agent.close()).await.unwrap();
}
