//! The `git_*` host functions and `pidroid:git` in a live agent. The repository a fetch answers with is made by the
//! `git` program, and what is received and checked out is checked with it. What packs and work folders can hold is
//! tested where the work is done (`core/gitpack/tests`, `src/git_store/checkout/tests.rs`).

use crate::common;

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use common::{fs_request, gate, git, inline, install, script, test_config, tool_call_sse, within};
use pidroid_core::agent::{Agent, AgentConfig};
use pidroid_core::broker::capability::Mode;
use pidroid_core::broker::path::{self, Verb};
use pidroid_core::broker::{ApprovalAnswer, GrantScope};
use pidroid_core::runtime::Message;
use pidroid_core::vfs::DirSharedFs;
use serde_json::{json, Value};
use test_support::ScriptedServer;

const REMOTE: &str = "http://git.test";
const REPO: &str = "/files/r";
const GITDIR: &str = "/files/r/.git";
const NO_SERVER: &str = "http://127.0.0.1:9";

/// Answers every request with `body`: the whole of it, or for `/hold` the first half and then nothing.
struct Remote {
    url: String,
    /// Connections the client closed while the answer was held.
    closed: Arc<AtomicUsize>,
}

impl Remote {
    fn start(body: Vec<u8>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let closed = Arc::new(AtomicUsize::new(0));
        let (body, count) = (Arc::new(body), closed.clone());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let (mut stream, body, count) = (stream.unwrap(), body.clone(), count.clone());
                std::thread::spawn(move || {
                    let mut head = Vec::new();
                    let mut byte = [0];
                    while !head.ends_with(b"\r\n\r\n") {
                        if stream.read(&mut byte).unwrap_or(0) == 0 {
                            return;
                        }
                        head.push(byte[0]);
                    }
                    let hold = head.starts_with(b"GET /hold");
                    let send = if hold { body.len() / 2 } else { body.len() };
                    let n = body.len();
                    let head = format!(
                        "HTTP/1.1 200 OK\r\ncontent-length: {n}\r\nconnection: close\r\n\r\n"
                    );
                    let sent = stream
                        .write_all(head.as_bytes())
                        .and_then(|()| stream.write_all(&body[..send]));
                    if hold && sent.is_ok() && stream.read(&mut byte).unwrap_or(0) == 0 {
                        count.fetch_add(1, Ordering::SeqCst);
                    }
                });
            }
        });
        Self { url, closed }
    }

    async fn wait_closed(&self) {
        let closed = async {
            while self.closed.load(Ordering::SeqCst) == 0 {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        };
        within("the connection closes", closed).await;
    }
}

/// A repository of two commits, and the answer of a server that sends both.
struct Origin {
    _dir: tempfile::TempDir,
    first: String,
    /// Has `big.bin` (17 MiB) and not `gone.txt`.
    second: String,
    answer: Vec<u8>,
}

fn origin() -> Origin {
    let dir = tempfile::tempdir().unwrap();
    let at = dir.path();
    git(at, &["init", "-q", "-b", "main"]);
    std::fs::create_dir(at.join("src")).unwrap();
    std::fs::write(at.join("src/a.txt"), "one\n").unwrap();
    std::fs::write(at.join("gone.txt"), "gone\n").unwrap();
    git(at, &["add", "."]);
    git(at, &["commit", "-q", "-m", "first"]);
    let first = git(at, &["rev-parse", "HEAD"]);
    std::fs::write(at.join("src/a.txt"), "two\n").unwrap();
    std::fs::write(at.join("big.bin"), vec![7; 17 << 20]).unwrap();
    std::fs::remove_file(at.join("gone.txt")).unwrap();
    git(at, &["add", "-A"]);
    git(at, &["commit", "-q", "-m", "second"]);
    let second = git(at, &["rev-parse", "HEAD"]);
    git(at, &["repack", "-a", "-d", "-q"]);
    let packs = std::fs::read_dir(at.join(".git/objects/pack")).unwrap();
    let pack = packs
        .map(|e| e.unwrap().path())
        .find(|p| p.extension().is_some_and(|e| e == "pack"))
        .unwrap();
    let mut answer = b"0008NAK\n".to_vec();
    for part in std::fs::read(pack).unwrap().chunks(1000) {
        answer.extend(format!("{:04x}\x01", part.len() + 5).into_bytes());
        answer.extend(part);
    }
    answer.extend(b"0000");
    Origin {
        _dir: dir,
        first,
        second,
        answer,
    }
}

struct Fixture {
    dir: tempfile::TempDir,
    agent: Agent,
    remote: Remote,
    origin: Origin,
}

/// A failed call: its `code`, `message` and data.
type Failed = Value;

impl Fixture {
    async fn new() -> Self {
        Self::with(NO_SERVER, |_| {}).await
    }

    async fn with(model: &str, edit: impl FnOnce(&mut AgentConfig)) -> Self {
        let origin = origin();
        let remote = Remote::start(origin.answer.clone());
        let dir = tempfile::tempdir().unwrap();
        let mut cfg = test_config(dir.path(), model);
        cfg.origin_rewrites
            .push((REMOTE.into(), remote.url.clone()));
        edit(&mut cfg);
        let agent = within("start", Agent::start(cfg)).await.unwrap();
        common::set_origin(&agent.grants(), REMOTE, Mode::Allow, GrantScope::Always).unwrap();
        // `/files` reads are allowed at first; each test says what it needs.
        let f = Self {
            dir,
            agent,
            remote,
            origin,
        };
        std::fs::create_dir_all(f.repo()).unwrap();
        git(&f.repo(), &["init", "-q", "-b", "main"]);
        f
    }

    fn repo(&self) -> PathBuf {
        self.dir.path().join("vfs/files/r")
    }

    fn grant(&self, verb: Verb, vfs: &str, mode: Mode) {
        let spec = common::spec(verb, path::fs(vfs).unwrap(), mode, GrantScope::Always);
        self.agent.grants().set(spec).unwrap();
    }

    /// Calls `name`: its value and buffers, or its error.
    async fn call(&self, name: &str, args: Value) -> Result<(Value, Vec<Vec<u8>>), Failed> {
        let out = self
            .agent
            .debug_host_call(name, Message::json(args.to_string()));
        let out = within(name, out).await.unwrap();
        let mut v: Value = serde_json::from_str(&out.json).unwrap();
        match v["ok"].as_bool() {
            Some(true) => Ok((v["value"].take(), out.bufs)),
            _ => Err(v["error"].take()),
        }
    }

    /// The code of the error `name` fails with.
    async fn code(&self, name: &str, args: Value) -> String {
        match self.call(name, args).await {
            Ok((v, _)) => panic!("{name} answered {v}"),
            Err(e) => e["code"].as_str().unwrap().to_owned(),
        }
    }

    /// Fetches `REMOTE` + `path`: the open body's id.
    async fn fetch(&self, path: &str) -> u64 {
        let args =
            json!({"method": "GET", "url": format!("{REMOTE}{path}"), "headers": [], "body": null});
        let out = self
            .agent
            .debug_host_call("fetch_open", Message::json(args.to_string()));
        let head: Value = serde_json::from_str(&within("fetch", out).await.unwrap().json).unwrap();
        head["id"].as_u64().unwrap()
    }

    async fn receive(&self) {
        let body = self.fetch("/").await;
        let args = json!({"body": body, "gitdir": GITDIR});
        self.call("git_receive", args).await.unwrap();
    }

    fn checkout(&self, commit: &str) -> Value {
        json!({"dir": REPO, "gitdir": GITDIR, "commit": commit})
    }
}

/// Names in the repository's pack folder.
fn packs(repo: &Path) -> Vec<String> {
    let dir = std::fs::read_dir(repo.join(".git/objects/pack"));
    dir.map_or_else(
        |_| Vec::new(),
        |d| {
            d.map(|e| e.unwrap().file_name().into_string().unwrap())
                .collect()
        },
    )
}

#[tokio::test]
async fn receives_reads_and_checks_out() {
    let f = Fixture::new().await;
    f.grant(Verb::Write, "/files", Mode::Allow);
    let body = f.fetch("/").await;
    let args = json!({"body": body, "gitdir": GITDIR});
    let (received, bufs) = f.call("git_receive", args).await.unwrap();
    assert_eq!(bufs, [b"0008NAK\n".to_vec()]);
    let pack = format!("pack-{}.pack", received["pack"].as_str().unwrap());
    assert!(packs(&f.repo()).contains(&pack), "{:?}", packs(&f.repo()));

    let Origin { first, second, .. } = &f.origin;
    git(&f.repo(), &["fsck", "--full", second]);
    let small = git(&f.repo(), &["rev-parse", &format!("{second}:src/a.txt")]);
    let big = git(&f.repo(), &["rev-parse", &format!("{second}:big.bin")]);
    let value = async |name, args| f.call(name, args).await.unwrap().0;
    let has = |oid: &str| json!({"gitdir": GITDIR, "oid": oid});
    let absent = "1".repeat(40);
    assert_eq!(value("git_has", has(&small)).await, true);
    assert_eq!(value("git_has", has(&absent)).await, false);
    let args = json!({"gitdir": GITDIR, "prefix": &small[..10]});
    assert_eq!(value("git_expand", args).await, json!([small]));
    let args = json!({"gitdir": GITDIR, "oids": [small, big]});
    assert_eq!(value("git_sizes", args).await, json!([4, 17 << 20]));
    let (read, bufs) = f.call("git_read", has(&small)).await.unwrap();
    assert_eq!((&read["type"], &*bufs[0]), (&json!("blob"), &b"two\n"[..]));
    // Contents too large for JS are refused by size; the checkout below writes them.
    let large = f.call("git_read", has(&big)).await.unwrap_err();
    assert_eq!(
        (&large["code"], &large["size"]),
        (&json!("too_large"), &json!(17 << 20))
    );
    let missing = f.call("git_read", has(&absent)).await.unwrap_err();
    assert_eq!(
        (&missing["code"], &missing["oid"]),
        (&json!("missing"), &json!(absent))
    );
    assert_eq!(f.code("git_read", has("HEAD")).await, "invalid");

    for commit in [first, second] {
        let done = value("git_checkout", f.checkout(commit)).await;
        assert_eq!(done, json!({"skipped": []}));
        git(&f.repo(), &["update-ref", "refs/heads/main", commit]);
        assert_eq!(git(&f.repo(), &["status", "--porcelain"]), "");
    }
    assert!(!f.repo().join("gone.txt").exists());

    // The user's change is not overwritten.
    std::fs::write(f.repo().join("src/a.txt"), "mine\n").unwrap();
    let conflict = f.call("git_checkout", f.checkout(first)).await.unwrap_err();
    assert_eq!(
        (&conflict["code"], &conflict["paths"]),
        (&json!("conflict"), &json!(["src/a.txt"]))
    );
    let args = json!({"path": format!("{REPO}/src/a.txt"), "storeIn": GITDIR});
    let id = value("git_hash", args).await;
    assert_eq!(
        git(&f.repo(), &["cat-file", "-p", id.as_str().unwrap()]),
        "mine"
    );
    within("close", f.agent.close()).await.unwrap();
}

#[tokio::test]
async fn each_call_needs_its_grant() {
    let shared_dir = tempfile::tempdir().unwrap();
    let shared = DirSharedFs::new();
    shared.add_tree("docs", shared_dir.path().to_path_buf());
    let f = Fixture::with(NO_SERVER, |cfg| cfg.shared = Some(Arc::new(shared))).await;
    let commit = f.origin.second.clone();
    let object = json!({"gitdir": GITDIR, "oid": commit});
    let hash = |store: bool| {
        let mut args = json!({"path": format!("{REPO}/.git/HEAD")});
        if store {
            args["storeIn"] = json!(GITDIR);
        }
        args
    };
    let receive = async || json!({"body": f.fetch("/").await, "gitdir": GITDIR});
    const NO: &str = "permission_denied";

    // Reading is allowed in `/files`, and allows no writing.
    assert_eq!(f.call("git_has", object.clone()).await.unwrap().0, false);
    f.call("git_hash", hash(false)).await.unwrap();
    assert_eq!(f.code("git_receive", receive().await).await, NO);
    assert_eq!(f.code("git_checkout", f.checkout(&commit)).await, NO);
    assert_eq!(f.code("git_hash", hash(true)).await, NO);
    assert!(packs(&f.repo()).is_empty());

    f.grant(Verb::Read, "/files", Mode::Deny);
    for (name, args) in [
        ("git_has", object.clone()),
        ("git_read", object),
        ("git_expand", json!({"gitdir": GITDIR, "prefix": "abcd"})),
        ("git_sizes", json!({"gitdir": GITDIR, "oids": []})),
        ("git_hash", hash(false)),
    ] {
        assert_eq!(f.code(name, args).await, NO, "{name}");
    }

    // A checkout reads the repository too.
    f.grant(Verb::Write, "/files", Mode::Allow);
    f.receive().await;
    assert_eq!(f.code("git_checkout", f.checkout(&commit)).await, NO);
    assert!(!f.repo().join("src").exists());

    f.grant(Verb::Read, "/shared", Mode::Allow);
    f.grant(Verb::Write, "/shared", Mode::Allow);
    let args = json!({"gitdir": "/shared/docs", "oid": commit});
    assert_eq!(f.code("git_has", args).await, "not_supported");
    let args = json!({"body": f.fetch("/").await, "gitdir": "/shared/docs"});
    assert_eq!(f.code("git_receive", args).await, "not_supported");
    within("close", f.agent.close()).await.unwrap();
}

/// The `git` tool's answer covers creating and changing files in its folder. Removing some asks once more.
#[tokio::test]
async fn a_checkout_asks_before_it_removes_files() {
    let f = Fixture::new().await;
    let mut folder = fs_request("write", REPO);
    folder["args"] = json!({"folder": true});
    let requests = json!([folder]);
    let asked = gate(&f.agent, "t1", requests.clone()).await;
    let pending = f.agent.approvals().pending().unwrap().remove(0);
    assert_eq!(asked["approvalId"], json!(pending.id.0));
    let once = ApprovalAnswer::Allow(GrantScope::Once);
    f.agent.approvals().answer(&pending.id, once).await.unwrap();
    let call = gate(&f.agent, "t1", requests).await["lease"].clone();
    assert!(call.is_string());

    let body = f.fetch("/").await;
    let args = json!({"body": body, "gitdir": GITDIR, "call": call});
    f.call("git_receive", args).await.unwrap();
    let checkout = |commit: &str| {
        let mut args = f.checkout(commit);
        args["call"] = call.clone();
        args
    };
    f.call("git_checkout", checkout(&f.origin.first))
        .await
        .unwrap();
    assert!(f.agent.approvals().pending().unwrap().is_empty());

    let answer = async {
        loop {
            if let Some(card) = f.agent.approvals().pending().unwrap().pop() {
                assert!(f.repo().join("gone.txt").exists());
                f.agent.approvals().answer(&card.id, once).await.unwrap();
                return card.request.to_string();
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    let (done, card) = tokio::join!(
        f.call("git_checkout", checkout(&f.origin.second)),
        within("a card", answer)
    );
    done.unwrap();
    assert!(card.starts_with("write /fs/files/r"), "{card}");
    assert!(!f.repo().join("gone.txt").exists());
    within("close", f.agent.close()).await.unwrap();
}

#[tokio::test]
async fn a_body_is_taken_once() {
    let model = ScriptedServer::start(vec![("/v1/messages", vec![script("data: x\n\n")])]).await;
    let f = Fixture::with(&model.origin(), |_| {}).await;
    f.grant(Verb::Write, "/files", Mode::Allow);
    let receive = |body: u64| json!({"body": body, "gitdir": GITDIR});
    let body = f.fetch("/").await;
    f.call("git_receive", receive(body)).await.unwrap();
    assert_eq!(f.code("git_receive", receive(body)).await, "invalid");
    assert_eq!(f.code("git_receive", receive(9_999)).await, "invalid");
    // A refused call has closed the body.
    let body = f.fetch("/hold").await;
    let args = json!({"body": body, "gitdir": "/files/none"});
    assert_eq!(f.code("git_receive", args).await, "not_found");
    f.remote.wait_closed().await;
    let read = Message::json(json!({"id": body}).to_string());
    let read = f.agent.debug_host_call("fetch_read", read).await;
    assert!(read.unwrap_err().contains("BadHandle"));

    let row = common::keyed_row().unwrap();
    let args = json!({
        "method": "POST",
        "url": format!("{}/v1/messages", row.origin),
        "headers": [common::key_header(&row.id)],
        "body": null,
    });
    let args = Message::json(args.to_string());
    let answer = f.agent.debug_host_call("fetch_open", args).await.unwrap();
    let answer: Value = serde_json::from_str(&answer.json).unwrap();
    let args = receive(answer["id"].as_u64().unwrap());
    assert_eq!(f.code("git_receive", args).await, "invalid");
    within("close", f.agent.close()).await.unwrap();
}

#[tokio::test]
async fn stop_ends_a_receive_and_its_connection() {
    let f = Fixture::new().await;
    f.grant(Verb::Write, "/files", Mode::Allow);
    let args = json!({"body": f.fetch("/hold").await, "gitdir": GITDIR, "abortId": "stop-1"});
    let stop = async {
        let progress = loop {
            let (now, _) = f
                .call("git_progress", json!({"id": "stop-1"}))
                .await
                .unwrap();
            if now["loaded"].as_u64().is_some_and(|n| n > 0) {
                break now;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        };
        assert_eq!(
            (&progress["phase"], &progress["unit"]),
            (&json!("Receiving objects"), &json!("bytes"))
        );
        let abort = Message::json(r#"{"id":"stop-1"}"#);
        f.agent
            .debug_host_call("broker_abort", abort)
            .await
            .unwrap();
        Instant::now()
    };
    let (code, stopped) = tokio::join!(f.code("git_receive", args), within("progress", stop));
    assert_eq!(code, "aborted");
    assert!(
        stopped.elapsed() < Duration::from_secs(1),
        "{:?}",
        stopped.elapsed()
    );
    f.remote.wait_closed().await;
    assert!(packs(&f.repo()).is_empty(), "{:?}", packs(&f.repo()));
    let now = f.call("git_progress", json!({"id": "stop-1"})).await;
    assert_eq!(now.unwrap().0, Value::Null);
    // The next call has its turn.
    f.receive().await;
    within("close", f.agent.close()).await.unwrap();
}

#[tokio::test]
async fn the_end_of_the_runtime_ends_its_jobs() {
    let f = Fixture::new().await;
    f.grant(Verb::Write, "/files", Mode::Allow);
    let args = json!({"body": f.fetch("/hold").await, "gitdir": GITDIR, "abortId": "left"});
    // Called by the runtime, which does not wait for it.
    let body = format!(
        "globalThis.left = __host.git_receive({}, []);",
        json!(args.to_string())
    );
    within("call", f.agent.debug_eval(&body)).await.unwrap();
    let begun = async {
        while f
            .call("git_progress", json!({"id": "left"}))
            .await
            .unwrap()
            .0
            .is_null()
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    within("progress", begun).await;
    within("close", f.agent.close()).await.unwrap();
    f.remote.wait_closed().await;
}

/// The module as an extension's tool uses it: the body of its own `fetch`, under its call.
#[tokio::test]
async fn an_extension_clones_through_the_module() {
    const CLONER: &str = r#"
import { defineExtension, defineTool } from "@earendil-works/pi-durable";
import { obj } from "@earendil-works/pi-schema";
import { checkout, readObject, receive } from "pidroid:git";
export const E = defineExtension({
  name: "cloner",
  tools: [defineTool({ name: "clone_it", description: "x", parameters: obj({}), execute: async (_args, _api, context) => {
    const gitdir = "/files/r/.git";
    const response = await fetch("http://git.test/", { signal: context.abortSignal });
    const { preamble, pack } = await receive(response, gitdir, context);
    const twice = await receive(response, gitdir, context).catch(e => e.code);
    const { type } = await readObject(gitdir, "COMMIT", context);
    const { skipped } = await checkout("/files/r", gitdir, "COMMIT", {}, context);
    const text = JSON.stringify([new TextDecoder().decode(preamble), pack?.length, twice, response.bodyUsed, type, skipped]);
    return { output: [{ type: "text", text }] };
  } })],
});
"#;
    let model = ScriptedServer::start(vec![(
        "/v1/messages",
        vec![
            script(&tool_call_sse("clone_it", &json!({}))),
            script(include_str!("fixtures/anthropic_hello.sse")),
        ],
    )])
    .await;
    let source = CLONER.to_owned();
    // The commit's id is the same in every fixture but for its time, so the extension is written once it is known.
    let origin = origin();
    let source = source.replace("COMMIT", &origin.second);
    let remote = Remote::start(origin.answer.clone());
    let dir = tempfile::tempdir().unwrap();
    install(dir.path(), &[inline("cloner", &source)]);
    let mut cfg = test_config(dir.path(), &model.origin());
    cfg.origin_rewrites
        .push((REMOTE.into(), remote.url.clone()));
    let agent = within("start", Agent::start(cfg)).await.unwrap();
    common::set_origin(&agent.grants(), REMOTE, Mode::Allow, GrantScope::Always).unwrap();
    let files = path::fs("/files").unwrap();
    let write = common::spec(Verb::Write, files, Mode::Allow, GrantScope::Always);
    agent.grants().set(write).unwrap();
    let repo = dir.path().join("vfs/files/r");
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);

    within("submit", agent.submit("go", "r1", None))
        .await
        .unwrap();
    let result = common::tool_results(&agent).await.pop().unwrap();
    assert_eq!(
        result, r#"["0008NAK\n",40,"invalid",true,"commit",[]]"#,
        "{result}"
    );
    assert_eq!(std::fs::read(repo.join("src/a.txt")).unwrap(), b"two\n");
    within("close", agent.close()).await.unwrap();
}
