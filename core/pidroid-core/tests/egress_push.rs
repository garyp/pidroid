//! Egress and git pushes (architecture spec §7.3): egress applies no rule of its own to a push. Only the `git` tool's
//! gate request asks before a force push or a remote delete.

use crate::common;

use std::path::Path;
use std::process::Command;
use std::time::Duration;

use common::git_server::GitServer;
use common::within;
use pidroid_core::agent::Agent;
use pidroid_core::broker::capability::Mode;
use pidroid_core::broker::{ApprovalAnswer, GrantScope};
use pidroid_core::runtime::Message;
use serde_json::{json, Value};

const HOST: &str = "http://git.test";
const ZERO: &str = "0000000000000000000000000000000000000000";

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

/// A server, a clone of its repository, and an agent whose user allowed everything at the host.
struct Repo {
    _server: GitServer,
    agent: Agent,
    /// The commit `main` was seeded with.
    seed: String,
    work: tempfile::TempDir,
    _data: tempfile::TempDir,
}

impl Repo {
    async fn start() -> Self {
        let server = GitServer::start();
        let work = tempfile::tempdir().unwrap();
        git(
            work.path(),
            &["clone", "-q", &format!("{}/demo.git", server.url), "."],
        );
        let seed = git(work.path(), &["rev-parse", "HEAD"]);
        let data = tempfile::tempdir().unwrap();
        let mut cfg = common::test_config(data.path(), "http://127.0.0.1:9");
        cfg.origin_rewrites.push((HOST.into(), server.url.clone()));
        let agent = within("start", Agent::start(cfg)).await.unwrap();
        common::set_origin(&agent.grants(), HOST, Mode::Allow, GrantScope::Always).unwrap();
        Self {
            _server: server,
            agent,
            seed,
            work,
            _data: data,
        }
    }

    /// Puts `oid` on the server as `name`, with a real git client.
    fn seed_ref(&self, oid: &str, name: &str) {
        git(
            self.work.path(),
            &["push", "-q", "-f", "origin", &format!("{oid}:{name}")],
        );
    }

    /// Where `name` is on the server.
    fn at(&self, name: &str) -> Option<String> {
        let out = git(self.work.path(), &["ls-remote", "origin", name]);
        out.split_whitespace().next().map(str::to_owned)
    }

    /// A push that deletes `name`, as raw JavaScript would send it: the HTTP status, or the refusal.
    async fn raw_delete(&self, old: &str, name: &str) -> Result<u64, String> {
        let command = format!("{old} {ZERO} {name}\0report-status\n");
        let body = format!("{:04x}{command}0000", command.len() + 4).into_bytes();
        let args = json!({
            "method": "POST", "url": format!("{HOST}/demo.git/git-receive-pack"),
            "headers": [["content-type", "application/x-git-receive-pack-request"]],
            "body": {"$buf": 0}, "requestId": null, "call": null,
        });
        let msg = Message {
            json: args.to_string(),
            bufs: vec![body],
        };
        let out = within("fetch_open", self.agent.debug_host_call("fetch_open", msg)).await?;
        let head: Value = serde_json::from_str(&out.json).unwrap();
        // The refs are settled once the whole answer was read.
        loop {
            let read = Message::json(json!({"id": head["id"]}).to_string());
            let out = within("fetch_read", self.agent.debug_host_call("fetch_read", read)).await?;
            if serde_json::from_str::<Value>(&out.json).unwrap()["done"] == true {
                return Ok(head["status"].as_u64().unwrap());
            }
        }
    }

    /// Waits for one card and answers it.
    async fn answer(&self, answer: ApprovalAnswer) {
        let card = within("a card", async {
            loop {
                if let Some(c) = self.agent.approvals().pending().unwrap().pop() {
                    return c;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await;
        self.agent
            .approvals()
            .answer(&card.id, answer)
            .await
            .unwrap();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_push_is_judged_by_the_hosts_permissions_alone() {
    let r = Repo::start().await;
    r.seed_ref(&r.seed, "refs/heads/b");
    r.raw_delete(&r.seed, "refs/heads/b").await.unwrap();
    assert_eq!(r.at("refs/heads/b"), None);
    let cards = r.agent.approvals().pending().unwrap();
    assert!(cards.is_empty(), "{cards:?}");
    within("close", r.agent.close()).await.unwrap();
}

/// What the `git` tool declares for a force push or a remote delete.
fn destructive_request() -> Value {
    let mut r = common::page_request("POST", &format!("{HOST}/demo.git/force-push"));
    r["args"]["always_ask"] = json!(true);
    r["args"]["push"] = json!([{"op": "delete", "ref": "refs/heads/b"}]);
    r
}

/// A lasting permission saved from a card of 2.2.0 (`covers`) or of 2.3.0 (`push`) covers the `git` tool's request.
#[tokio::test(flavor = "multi_thread")]
async fn a_saved_force_push_permission_still_covers_the_git_tools_request() {
    let mut from_2_2_0 = destructive_request();
    let args = from_2_2_0["args"].as_object_mut().unwrap();
    args.remove("push");
    args.insert(
        "covers".into(),
        json!("force push to, or delete, any branch or tag in this repository"),
    );
    for (release, saved) in [("2.2.0", from_2_2_0), ("2.3.0", destructive_request())] {
        let r = Repo::start().await;
        let v = common::gate(&r.agent, "saved", json!([saved])).await;
        assert_eq!(v["verdict"], "ask", "{release}: {v}");
        r.answer(ApprovalAnswer::Allow(GrantScope::Always)).await;
        let v = common::gate(&r.agent, "later", json!([destructive_request()])).await;
        assert_eq!(v["verdict"], "allow", "{release}: {v}");
        within("close", r.agent.close()).await.unwrap();
    }
}
