//! Egress and git pushes (architecture spec §7.3, "Git pushes"): raw `fetch_open` calls, as any JavaScript could make
//! them, against `git http-backend`. The user allowed the whole host, so only the rule for destructive pushes stands
//! between a request and the repository.

use crate::common;

use std::io::Write as _;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use base64::Engine as _;
use common::git_server::GitServer;
use common::within;
use pidroid_core::agent::Agent;
use pidroid_core::broker::capability::Mode;
use pidroid_core::broker::{ApprovalAnswer, GrantScope, PendingApproval};
use pidroid_core::runtime::Message;
use serde_json::{json, Value};

const HOST: &str = "http://git.test";
const ZERO: &str = "0000000000000000000000000000000000000000";
const RECEIVE_PACK: &str = "/demo.git/git-receive-pack";
const PUSH_TYPE: &str = "application/x-git-receive-pack-request";

/// Runs git in `dir` with `stdin` and returns what it printed.
fn git_with(dir: &Path, args: &[&str], stdin: &str) -> Vec<u8> {
    let mut child = Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_AUTHOR_NAME", "T")
        .env("GIT_AUTHOR_EMAIL", "t@example.com")
        .env("GIT_COMMITTER_NAME", "T")
        .env("GIT_COMMITTER_EMAIL", "t@example.com")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(stdin.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    out.stdout
}

fn git(dir: &Path, args: &[&str]) -> String {
    String::from_utf8(git_with(dir, args, ""))
        .unwrap()
        .trim()
        .to_owned()
}

/// A server, a clone of its repository, and an agent whose user allowed everything at the host.
struct Repo {
    server: GitServer,
    agent: Agent,
    /// The commit `main` was seeded with.
    seed: String,
    work: tempfile::TempDir,
    _data: tempfile::TempDir,
    calls: usize,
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
            server,
            agent,
            seed,
            work,
            _data: data,
            calls: 0,
        }
    }

    /// An empty commit on `parent`.
    fn commit(&self, parent: &str, message: &str) -> String {
        let tree = git(
            self.work.path(),
            &["rev-parse", &format!("{}^{{tree}}", self.seed)],
        );
        git(
            self.work.path(),
            &["commit-tree", &tree, "-p", parent, "-m", message],
        )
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

    /// A pack of what `new` has and `known` lacks, with whole objects.
    fn pack(&self, new: &str, known: &[&str]) -> Vec<u8> {
        let revs: String = std::iter::once(format!("{new}\n"))
            .chain(known.iter().map(|k| format!("^{k}\n")))
            .collect();
        git_with(
            self.work.path(),
            &["pack-objects", "-q", "--revs", "--stdout", "--window=0"],
            &revs,
        )
    }

    /// The `x-pidroid-git-ancestry` value for `commits`.
    fn ancestry(&self, commits: &[&str]) -> String {
        let mut raw = Vec::new();
        for c in commits {
            let content = git_with(self.work.path(), &["cat-file", "commit", c], "");
            raw.extend(format!("commit {}\0", content.len()).into_bytes());
            raw.extend(content);
        }
        base64::engine::general_purpose::STANDARD.encode(raw)
    }

    /// A lease token of a tool call that declared `requests`, all of them allowed.
    async fn live(&mut self, requests: Value) -> String {
        self.calls += 1;
        let v = common::gate(&self.agent, &format!("t{}", self.calls), requests).await;
        assert_eq!(v["verdict"], "allow", "{v}");
        v["lease"].as_str().unwrap().to_owned()
    }

    /// `POST path` with `body`, as raw JavaScript would send it: the HTTP status, or the refusal.
    async fn post(
        &self,
        path: &str,
        headers: &[(&str, &str)],
        body: Vec<u8>,
        call: Option<&str>,
    ) -> Result<u64, String> {
        let args = json!({
            "method": "POST", "url": format!("{HOST}{path}"), "headers": headers,
            "body": {"$buf": 0}, "requestId": null, "call": call,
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

    /// The ordinary push of `body`.
    async fn push(&self, body: Vec<u8>, call: Option<&str>) -> Result<u64, String> {
        self.post(RECEIVE_PACK, &[("content-type", PUSH_TYPE)], body, call)
            .await
    }

    /// Waits for one card and answers it.
    async fn answer(&self, answer: ApprovalAnswer) -> PendingApproval {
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
        card
    }

    fn no_cards(&self) {
        let left = self.agent.approvals().pending().unwrap();
        assert!(left.is_empty(), "{left:?}");
    }
}

fn pkt(line: &str) -> Vec<u8> {
    format!("{:04x}{line}", line.len() + 4).into_bytes()
}

/// A receive-pack request body: `(old, new, ref)` commands, then `pack`.
fn body(commands: &[(&str, &str, &str)], pack: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    for (i, (old, new, name)) in commands.iter().enumerate() {
        let caps = if i == 0 { "\0 report-status" } else { "" };
        out.extend(pkt(&format!("{old} {new} {name}{caps}\n")));
    }
    out.extend(b"0000");
    out.extend(pack);
    out
}

fn gzip(data: &[u8]) -> Vec<u8> {
    let mut e = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    e.write_all(data).unwrap();
    e.finish().unwrap()
}

fn needs_card<T: std::fmt::Debug>(r: Result<T, String>) {
    assert!(
        r.as_ref()
            .is_err_and(|e| e.starts_with("CapabilityRequired: ") && e.contains("/force-push")),
        "{r:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_push_that_deletes_or_overwrites_is_refused_without_its_card() {
    let r = Repo::start().await;
    let ahead = r.commit(&r.seed, "ahead");
    let aside = r.commit(&r.seed, "aside");
    r.seed_ref(&ahead, "refs/heads/b");
    r.seed_ref(&ahead, "refs/tags/v1");

    needs_card(
        r.push(body(&[(&ahead, ZERO, "refs/heads/b")], b""), None)
            .await,
    );
    needs_card(
        r.push(body(&[(&ahead, ZERO, "refs/tags/v1")], b""), None)
            .await,
    );
    let pack = r.pack(&aside, &[&r.seed]);
    needs_card(
        r.push(body(&[(&ahead, &aside, "refs/heads/b")], &pack), None)
            .await,
    );
    // Moving a branch back sends no objects at all.
    let empty = r.pack(&r.seed, &[&r.seed]);
    needs_card(
        r.push(body(&[(&ahead, &r.seed, "refs/heads/b")], &empty), None)
            .await,
    );
    // A harmless command does not hide a harmful one.
    needs_card(
        r.push(
            body(
                &[
                    (ZERO, &aside, "refs/heads/new"),
                    (&ahead, ZERO, "refs/heads/b"),
                ],
                &pack,
            ),
            None,
        )
        .await,
    );
    assert_eq!(r.at("refs/heads/b"), Some(ahead.clone()));
    assert_eq!(r.at("refs/tags/v1"), Some(ahead));
    assert_eq!(r.at("refs/heads/new"), None);
    r.no_cards();
    within("close", r.agent.close()).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_fast_forward_and_a_new_branch_need_no_card() {
    let mut r = Repo::start().await;
    let one = r.commit(&r.seed, "one");
    let two = r.commit(&one, "two");
    // The pack holds every commit between the old tip and the new one.
    let pack = r.pack(&two, &[&r.seed]);
    r.push(body(&[(&r.seed, &two, "refs/heads/main")], &pack), None)
        .await
        .unwrap();
    assert_eq!(r.at("refs/heads/main"), Some(two.clone()));
    r.push(
        body(&[(ZERO, &two, "refs/heads/copy")], &r.pack(&two, &[&two])),
        None,
    )
    .await
    .unwrap();
    assert_eq!(r.at("refs/heads/copy"), Some(two.clone()));

    // The remote has these commits already, so the pack is empty and proves nothing.
    let three = r.commit(&two, "three");
    let four = r.commit(&three, "four");
    r.seed_ref(&four, "refs/heads/feature");
    let onto = body(
        &[(&two, &four, "refs/heads/main")],
        &r.pack(&four, &[&four]),
    );
    needs_card(r.push(onto.clone(), None).await);
    // The commits themselves do, and stay here.
    let chain = r.ancestry(&[&four, &three]);
    let headers = [
        ("content-type", PUSH_TYPE),
        ("X-PiDroid-Git-Ancestry", chain.as_str()),
    ];
    r.post(RECEIVE_PACK, &headers, onto, None).await.unwrap();
    assert_eq!(r.at("refs/heads/main"), Some(four.clone()));
    // A chain that does not reach the old tip is no proof.
    let aside = r.commit(&two, "aside");
    let chain = r.ancestry(&[&aside]);
    let headers = [
        ("content-type", PUSH_TYPE),
        ("x-pidroid-git-ancestry", chain.as_str()),
    ];
    let over = body(
        &[(&four, &aside, "refs/heads/main")],
        &r.pack(&aside, &[&two]),
    );
    needs_card(r.post(RECEIVE_PACK, &headers, over, None).await);
    assert_eq!(r.at("refs/heads/main"), Some(four));
    let sent = r.server.headers();
    assert!(
        sent.iter()
            .all(|h| h.get("x-pidroid-git-ancestry").is_none()),
        "{sent:?}"
    );
    r.no_cards();
    within("close", r.agent.close()).await.unwrap();
}

/// The ways a delete could be dressed up so that the server still understands it.
#[tokio::test(flavor = "multi_thread")]
async fn a_delete_in_disguise_is_refused() {
    let r = Repo::start().await;
    r.seed_ref(&r.seed, "refs/heads/b");
    let delete = body(&[(&r.seed, ZERO, "refs/heads/b")], b"");
    let typed = ("content-type", PUSH_TYPE);
    for (path, headers) in [
        ("/demo.git/git-receive%2Dpack", vec![typed]),
        ("/demo.git/git-receive-pack?x=1", vec![typed]),
        ("/demo.git//git-receive-pack", vec![typed]),
        (RECEIVE_PACK, vec![("content-type", "text/plain")]),
        ("/elsewhere", vec![]),
    ] {
        needs_card(r.post(path, &headers, delete.clone(), None).await);
    }
    let zipped = gzip(&delete);
    let mut signed = pkt("push-cert\0 report-status\n");
    signed.extend(&delete);
    for (path, headers, body) in [
        (
            RECEIVE_PACK,
            vec![typed, ("content-encoding", "gzip")],
            zipped.clone(),
        ),
        (
            "/demo.git/git-receive%2Dpack",
            vec![("Content-Encoding", "x-gzip")],
            zipped.clone(),
        ),
        (
            "/elsewhere",
            vec![typed, ("content-encoding", "gzip")],
            zipped,
        ),
        (RECEIVE_PACK, vec![typed], signed),
        (
            RECEIVE_PACK,
            vec![typed],
            delete[..delete.len() - 4].to_vec(),
        ),
    ] {
        let out = r.post(path, &headers, body, None).await;
        assert!(
            out.as_ref()
                .is_err_and(|e| e.starts_with("CapabilityDenied: ") && e.contains("git push")),
            "{path}: {out:?}"
        );
    }
    assert_eq!(r.at("refs/heads/b"), Some(r.seed.clone()));
    r.no_cards();
    within("close", r.agent.close()).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_card_says_what_the_push_does_and_allows_only_that() {
    let mut r = Repo::start().await;
    for name in ["refs/heads/a", "refs/heads/b"] {
        r.seed_ref(&r.seed, name);
    }
    let call = r.live(json!([])).await;
    let delete = |name: &str| body(&[(&r.seed, ZERO, name)], b"");
    let (pushed, card) = tokio::join!(
        r.push(delete("refs/heads/a"), Some(&call)),
        r.answer(ApprovalAnswer::Allow(GrantScope::Once))
    );
    pushed.unwrap();
    assert_eq!(
        card.what,
        "write wants to delete a branch in a repository at git.test, which may not be reversible"
    );
    assert_eq!(r.at("refs/heads/a"), None);
    // The answer was for `a`, not for `b`.
    let (pushed, _) = tokio::join!(
        r.push(delete("refs/heads/b"), Some(&call)),
        r.answer(ApprovalAnswer::Deny(GrantScope::Once))
    );
    assert!(
        pushed
            .as_ref()
            .is_err_and(|e| e.starts_with("CapabilityDenied: Denied by the user")),
        "{pushed:?}"
    );
    assert_eq!(r.at("refs/heads/b"), Some(r.seed.clone()));
    within("close", r.agent.close()).await.unwrap();
}

/// PiDroid 2.2.0 declared a force push as a marked request that names no ref, and saved a lasting answer to it as a
/// grant at the repository's `/force-push`.
#[tokio::test(flavor = "multi_thread")]
async fn a_lasting_permission_from_2_2_0_still_covers_destructive_pushes() {
    let r = Repo::start().await;
    r.seed_ref(&r.seed, "refs/heads/b");
    let mut old = common::page_request("POST", &format!("{HOST}/demo.git/force-push"));
    old["args"]["always_ask"] = json!(true);
    old["args"]["covers"] = json!("force push to, or delete, any branch or tag in this repository");
    let v = common::gate(&r.agent, "old", json!([old])).await;
    assert_eq!(v["verdict"], "ask", "{v}");
    r.answer(ApprovalAnswer::Allow(GrantScope::Always)).await;
    r.push(body(&[(&r.seed, ZERO, "refs/heads/b")], b""), None)
        .await
        .unwrap();
    assert_eq!(r.at("refs/heads/b"), None);
    within("close", r.agent.close()).await.unwrap();
}
