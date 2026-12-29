//! The `tickets` built-in in the real runtime, over a clone of a repository that keeps tickets in `.tickets/`
//! (`tests/fixtures/git_server.mjs`, served as `http://git.test`): the tools create, start, add a dependency, note and
//! list tickets, `git` commits and pushes them, and the server's repository has the new ticket in tk's layout. Once the
//! user makes the clone the conversation's folder, the requests to the model carry the tickets section (a request
//! after the first one only has what changed since the one before, so the section appears in the first request that
//! follows the change), with no grant on the folder.

use crate::common;

use common::git_server::{script_git_ok, GitServer};
use common::{script, test_config, tool_calls_sse, tool_results, within};

use std::process::Command;

use pidroid_core::agent::{Agent, SubmitOutcome};
use pidroid_core::broker::capability::Mode;
use pidroid_core::broker::path::{self, Verb};
use pidroid_core::broker::GrantScope;
use serde_json::{json, Value};
use test_support::ScriptedServer;

const HELLO: &str = include_str!("fixtures/anthropic_hello.sse");
const REMOTE: &str = "http://git.test";
const SECTION: &str = "keeps tickets in .tickets/: use ticket_list, ticket_show and ticket_write";
const FOLDER_LINE: &str =
    "Working folder: /files/repos/demo. Relative paths in tools resolve here.";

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

/// The body of every request the model received. The first carries the system prompt; later ones carry only what
/// changed since, which includes a section that has just appeared.
fn request_bodies(model: &ScriptedServer) -> Vec<String> {
    model
        .requests()
        .iter()
        .map(|r| String::from_utf8_lossy(&r.body).into_owned())
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn tickets_are_written_in_a_clone_and_pushed_in_tks_layout() {
    let server = GitServer::start();
    let dir = tempfile::tempdir().unwrap();
    let url = format!("{REMOTE}/demo.git");
    let repo = "/files/repos/demo";
    let git = |op: &str, args: Value| {
        let call = json!({"op": op, "dir": repo, "args": args});
        json!({"code": format!("text(JSON.stringify(await tools.git({call})));")})
    };
    // One script runs the whole ticket session, so the new ticket's id (the tool's result text) feeds the next calls.
    let session = format!(
        r#"
const run = async (name, args) => {{
  const r = await tools[name]({{ dir: {repo:?}, ...args }});
  return typeof r === "string" ? r : JSON.stringify(r);
}};
const created = await run("ticket_write", {{ action: "create", title: "Written by the model", tags: ["demo"] }});
const id = created.match(/demo-[0-9a-z]{{4}}/)[0];
const out = {{ created, id }};
out.start = await run("ticket_write", {{ action: "start", id }});
out.dep = await run("ticket_write", {{ action: "dep", id, target: "demo-bbbb" }});
out.note = await run("ticket_write", {{ action: "note", id, text: "checked in the runtime" }});
out.ready = await run("ticket_list", {{ view: "ready" }});
out.show = await run("ticket_show", {{ id }});
text(JSON.stringify(out));
"#
    );
    let calls = vec![
        ("codemode", git("clone", json!({"url": url}))),
        ("codemode", json!({"code": session})),
        ("codemode", git("add", json!({"filepath": ".tickets"}))),
        (
            "codemode",
            git("commit", json!({"message": "Add a ticket"})),
        ),
        ("codemode", git("push", json!({"url": url, "ref": "main"}))),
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
    // Reads under /files are allowed by default; the section's check needs no grant.
    grant(&agent, Verb::Write, "/files");

    let cloned = step(&agent, 0).await;
    assert!(!cloned.contains("rror"), "clone: {cloned}");
    let conversation = agent.selected_conversation().unwrap();
    within("folder", agent.set_conversation_folder(&conversation, repo))
        .await
        .unwrap();

    let ran = step(&agent, 1).await;
    // The result is the script's output behind a framing note; the output is one JSON line.
    let line = ran
        .lines()
        .find(|l| l.starts_with('{'))
        .expect("the script's JSON line");
    let out: Value =
        serde_json::from_str(line).unwrap_or_else(|e| panic!("ticket session: {e}: {ran}"));
    let id = out["id"].as_str().unwrap().to_string();
    assert!(id.starts_with("demo-"), "{out}");
    for key in ["start", "dep", "note", "ready", "show"] {
        assert!(!out[key].as_str().unwrap().contains("rror"), "{key}: {out}");
    }
    let ready = out["ready"].as_str().unwrap();
    // The new ticket depends on `demo-bbbb`, which depends on the open `demo-aaaa`: only `demo-aaaa` is ready.
    assert!(ready.contains("demo-aaaa"), "{ready}");
    assert!(!ready.contains(&id), "{ready}");
    let shown = out["show"].as_str().unwrap();
    assert!(
        shown.contains("Written by the model") && shown.contains("checked in the runtime"),
        "{shown}"
    );

    for n in 2..=3 {
        let r = step(&agent, n).await;
        assert!(!r.contains("rror"), "step {n}: {r}");
    }
    let pushed = step(&agent, 4).await;
    assert!(script_git_ok(&pushed), "push: {pushed}");

    // The tickets section shows once the conversation's folder is the clone, which has `.tickets/`: the clone's two
    // requests (in the conversation's own folder) do not have it, the next one does, with the working folder's line.
    let bodies = request_bodies(&model);
    assert!(
        !bodies[..2]
            .iter()
            .any(|b| b.contains(SECTION) || b.contains(FOLDER_LINE)),
        "a request before the folder changed has its sections"
    );
    assert!(
        bodies[2].contains(SECTION) && bodies[2].contains(FOLDER_LINE),
        "the first request in the clone's folder lacks the sections"
    );

    // A real git client sees the ticket on the server, in tk's layout.
    let check = tempfile::tempdir().unwrap();
    let work = check.path().join("c");
    let out = Command::new("git")
        .args([
            "clone",
            "--branch",
            "main",
            &format!("{}/demo.git", server.url),
        ])
        .arg(&work)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let file = std::fs::read_to_string(work.join(format!(".tickets/{id}.md"))).unwrap();
    assert!(
        file.starts_with(&format!(
            "---\nid: {id}\nstatus: in_progress\ndeps: [demo-bbbb]\nlinks: []\ncreated: "
        )),
        "{file}"
    );
    assert!(
        file.contains("\ntype: task\npriority: 2\ntags: [demo]\n---\n# Written by the model\n"),
        "{file}"
    );
    assert!(
        file.contains("\n## Notes\n") && file.contains("checked in the runtime"),
        "{file}"
    );
    assert!(work.join(".tickets/demo-aaaa.md").exists());
    within("close", agent.close()).await.unwrap();
}
