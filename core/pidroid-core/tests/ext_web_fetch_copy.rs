//! Plan 2c Task 5: `web_fetch` is built exactly as an installed extension would be. A copy of
//! its source (`runtime-js/src/builtins/web-fetch/{index.ts,package.json}`, the tool renamed
//! `web_fetch2` and the extension `web-fetch-copy`) is proposed and installed through the
//! ordinary path, and then behaves as the built-in does: the same cards (the gate's, each
//! redirect hop's, the local-network one) and the same results, on the same servers.

mod common;

use std::future::Future;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use common::{test_config, tool_details};
use pidroid_core::agent::SubmitOutcome;
use pidroid_core::app::{App, AppConfig, AppStatus};
use pidroid_core::broker::capability::{card_fields, Capability, Mode};
use pidroid_core::broker::{ApprovalAnswer, GrantScope, GrantSpec, PendingApproval, Target};
use pidroid_core::waker::RecordingPlatform;
use serde_json::{json, Value};
use test_support::{ScriptedServer, Step};

const HELLO: &str = include_str!("fixtures/anthropic_hello.sse");
const BUILTIN_TS: &str = include_str!("../../../runtime-js/src/builtins/web-fetch/index.ts");
const BUILTIN_PKG: &str = include_str!("../../../runtime-js/src/builtins/web-fetch/package.json");
const TOOL: &str = "web_fetch";
const COPY_TOOL: &str = "web_fetch2";
const COPY: &str = "web-fetch-copy";
/// The copy's tests: the sandbox loads its source (`pidroid:html` is a mock there).
const COPY_TEST: &str = r#"import { describe, expect, it } from "vitest";
import { bodyKind } from "./index.ts";

describe("web_fetch2", () => {
  it("loads", () => {
    expect(bodyKind("text/html")).toBe("html");
  });
});
"#;

fn script(fixture: &str) -> Vec<Step> {
    let mut steps: Vec<Step> = fixture
        .split_inclusive("\n\n")
        .map(|ev| Step::Chunk(ev.as_bytes().to_vec()))
        .collect();
    steps.push(Step::End);
    steps
}

/// One Anthropic SSE answer that calls `tool` with `input`.
fn tool_call_sse(tool: &str, input: &Value) -> String {
    let ev = |t: &str, d: Value| format!("event: {t}\ndata: {d}\n\n");
    [
        ev(
            "message_start",
            json!({"type":"message_start","message":{"id":"msg_0","type":"message","role":"assistant","model":"claude-haiku-5-5","content":[],"stop_reason":null,"stop_sequence":null,"usage":{"input_tokens":10,"output_tokens":0}}}),
        ),
        ev(
            "content_block_start",
            json!({"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":"toolu_1","name":tool,"input":{}}}),
        ),
        ev(
            "content_block_delta",
            json!({"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":input.to_string()}}),
        ),
        ev(
            "content_block_stop",
            json!({"type":"content_block_stop","index":0}),
        ),
        ev(
            "message_delta",
            json!({"type":"message_delta","delta":{"stop_reason":"tool_use","stop_sequence":null},"usage":{"output_tokens":12}}),
        ),
        ev("message_stop", json!({"type":"message_stop"})),
    ]
    .concat()
}

async fn within<T>(what: &str, f: impl Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(120), f)
        .await
        .unwrap_or_else(|_| panic!("{what} did not finish within 120 s"))
}

/// The copy's `index.ts`: the built-in's, with its one tool name and its one extension name
/// changed.
fn copy_source() -> String {
    let mut src = BUILTIN_TS.to_string();
    for (from, to) in [
        (
            format!("name: \"{TOOL}\""),
            format!("name: \"{COPY_TOOL}\""),
        ),
        (
            "name: \"web-fetch\"".to_string(),
            format!("name: \"{COPY}\""),
        ),
    ] {
        assert_eq!(src.matches(&from).count(), 1, "{from}");
        src = src.replacen(&from, &to, 1);
    }
    src
}

/// The copy's `package.json`: the built-in's, renamed, with the entry and tests a draft lists.
fn copy_package() -> String {
    let mut pkg: Value = serde_json::from_str(BUILTIN_PKG).unwrap();
    pkg["name"] = json!(COPY);
    pkg["description"] = json!("A copy of the web-fetch built-in.");
    pkg["type"] = json!("module");
    let p = pkg["pidroid"].as_object_mut().unwrap();
    p.insert("extensions".into(), json!(["./index.ts"]));
    p.insert("test".into(), json!("./test.ts"));
    for key in ["capabilities", "toolViews"] {
        let tools = p[key].as_object_mut().unwrap();
        let entry = tools.remove(TOOL).unwrap();
        assert!(tools.is_empty(), "{key}: one tool");
        tools.insert(COPY_TOOL.into(), entry);
    }
    serde_json::to_string_pretty(&pkg).unwrap() + "\n"
}

/// The `pidroid:*` modules `src` imports.
fn pidroid_imports(src: &str) -> Vec<String> {
    let re = regex::Regex::new(r#"(?:from|import)\s*"(pidroid:[^"]*)""#).unwrap();
    re.captures_iter(src).map(|c| c[1].to_string()).collect()
}

/// Writes the copy's draft into the agent's workspace.
fn write_draft(dir: &Path) {
    let d = dir.join(format!("vfs/workspace/ext-drafts/{COPY}"));
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join("package.json"), copy_package()).unwrap();
    std::fs::write(d.join("index.ts"), copy_source()).unwrap();
    std::fs::write(d.join("test.ts"), COPY_TEST).unwrap();
}

/// What is compared of a card: the tool (the copy's renamed), the capability, the request's
/// fields (its URL), `local_network`, `site_allowed` and `once_allowed`.
type CardShape = (
    String,
    String,
    Vec<(&'static str, String)>,
    bool,
    bool,
    bool,
);

fn shape(card: &PendingApproval) -> CardShape {
    (
        card.tool.replace(COPY_TOOL, TOOL),
        card.request.capability().to_string(),
        card_fields(&card.request),
        card.local_network,
        card.site_allowed,
        card.once_allowed,
    )
}

/// The first pending card, once one is filed.
async fn first_card(app: &App) -> PendingApproval {
    within("a card", async {
        loop {
            let pending = app
                .with_agent(async |a| a.approvals().pending().unwrap())
                .await
                .unwrap();
            if let Some(card) = pending.into_iter().next() {
                return card;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
}

fn pending(app: &App) -> impl Future<Output = Vec<PendingApproval>> + '_ {
    async move {
        app.with_agent(async |a| a.approvals().pending().unwrap())
            .await
            .unwrap()
    }
}

/// One scenario's servers: each requested path, in order, after each run.
struct Servers(Vec<ScriptedServer>);

impl Servers {
    fn paths(&self) -> Vec<Vec<String>> {
        self.0
            .iter()
            .map(|s| s.requests().into_iter().map(|r| r.path).collect())
            .collect()
    }
}

/// What one run of a tool did: its cards, the request paths of each server as each card was
/// filed and at the end, its result and details (`_pidroid` left out).
#[derive(Debug, PartialEq)]
struct Run {
    cards: Vec<CardShape>,
    /// Each card's description (the tool's name in it the built-in's).
    descriptions: Vec<String>,
    seen: Vec<Vec<Vec<String>>>,
    result: String,
    details: Value,
}

/// Runs a turn whose model calls `tool` with `url`, answering its cards in order with
/// `answers` (a card the turn parks on, then the hop cards filed while the call runs).
async fn run(
    app: &App,
    tool: &str,
    url: &str,
    answers: &[ApprovalAnswer],
    servers: &Servers,
    rid: &str,
) -> Run {
    let before = servers.paths();
    let since = |now: Vec<Vec<String>>| -> Vec<Vec<String>> {
        now.into_iter()
            .zip(&before)
            .map(|(n, b)| n[b.len()..].to_vec())
            .collect()
    };
    // How many cards the answerer has answered, each counted once its `answer` returned (the
    // answer delivered, not only stored).
    let (answered_tx, answered_rx) = tokio::sync::watch::channel(0usize);
    let driver = async {
        let out = app
            .with_agent(async |a| a.submit(&format!("fetch {url}"), rid, None).await)
            .await
            .unwrap()
            .unwrap();
        if out == SubmitOutcome::Parked {
            let mut rx = answered_rx.clone();
            within("the parked card answered", rx.wait_for(|n| *n >= 1))
                .await
                .unwrap();
            app.with_agent(async |a| a.resume().await)
                .await
                .unwrap()
                .unwrap();
        }
    };
    let answerer = async {
        let mut cards = Vec::new();
        let mut seen = Vec::new();
        for answer in answers {
            let card = first_card(app).await;
            assert_eq!(card.tool, tool);
            seen.push(since(servers.paths()));
            app.with_agent(async |a| a.approvals().answer(&card.id, *answer).await)
                .await
                .unwrap()
                .unwrap();
            cards.push((shape(&card), card.description.replace(COPY_TOOL, TOOL)));
            answered_tx.send_modify(|n| *n += 1);
        }
        (cards, seen)
    };
    let ((), (shaped, mut seen)) =
        within("the turn", async { tokio::join!(driver, answerer) }).await;
    // The driver's resume returns while a hop's card waits (plan 2c Task 7): once every card is
    // answered, one more runs the call to its end.
    within("the turn's end", app.with_agent(async |a| a.resume().await))
        .await
        .unwrap()
        .unwrap();
    assert!(pending(app).await.is_empty(), "every card answered");
    seen.push(since(servers.paths()));
    let (results, details) = app
        .with_agent(async |a| {
            let out = a
                .debug_call("agent", "debugToolResults", "[]")
                .await
                .unwrap();
            let results: Vec<String> = serde_json::from_str(&out).unwrap();
            (results, tool_details(a).await)
        })
        .await
        .unwrap();
    let mut details = details.last().unwrap().clone();
    if let Some(d) = details.as_object_mut() {
        d.remove("_pidroid");
    }
    let (cards, descriptions) = shaped.into_iter().unzip();
    Run {
        cards,
        descriptions,
        seen,
        result: results.last().unwrap().replace(COPY_TOOL, TOOL),
        details,
    }
}

async fn grant_site(app: &App, origin: &str) {
    let origin = origin.to_string();
    app.with_agent(async |a| {
        a.grants()
            .set(GrantSpec {
                capability: Capability::Net { origin },
                target: Target::Any,
                mode: Mode::Allow,
                scope: GrantScope::Always,
            })
            .unwrap()
    })
    .await
    .unwrap();
}

fn redirect(to: &str) -> Vec<Step> {
    vec![Step::Redirect(302, to.into()), Step::End]
}

fn text_page(body: &str) -> Vec<Step> {
    vec![
        Step::Header("content-type", "text/plain".into()),
        Step::Chunk(body.as_bytes().to_vec()),
        Step::End,
    ]
}

/// `n` scripts of `steps()`, one per run.
fn times(n: usize, steps: impl Fn() -> Vec<Step>) -> Vec<Vec<Step>> {
    (0..n).map(|_| steps()).collect()
}

/// The source of the copy imports no `pidroid:` module but `pidroid:html`, as the built-in.
#[test]
fn copy_imports_only_public_modules() {
    assert_eq!(pidroid_imports(BUILTIN_TS), vec!["pidroid:html"]);
    assert_eq!(pidroid_imports(&copy_source()), vec!["pidroid:html"]);
}

#[tokio::test]
async fn extension_copy_of_web_fetch_matches_builtin() {
    let once = ApprovalAnswer::Allow(GrantScope::Once);
    let deny = ApprovalAnswer::Deny(GrantScope::Once);
    let local = ScriptedServer::start(vec![("/x", times(2, || text_page("local")))]).await;
    let local_origin = local.origin();
    let target = format!("{local_origin}/x");
    // One origin (and servers) per scenario, each path served once per run.
    let scenarios: Vec<(&str, Vec<ScriptedServer>)> = vec![
        // 1. A plain page: the gate's card.
        (
            "http://p1.test",
            vec![ScriptedServer::start(vec![("/a", times(2, || text_page("a")))]).await],
        ),
        // 2. A same-origin redirect after "Allow this page": the hop asks.
        (
            "http://p2.test",
            vec![
                ScriptedServer::start(vec![
                    ("/a", times(2, || redirect("/b"))),
                    ("/b", times(2, || text_page("b"))),
                ])
                .await,
            ],
        ),
        // 3. A cross-origin redirect from a granted site.
        (
            "http://p3.test",
            vec![
                ScriptedServer::start(vec![("/a", times(2, || redirect("http://o3.test/x")))])
                    .await,
                ScriptedServer::start(vec![("/x", times(2, || text_page("other")))]).await,
            ],
        ),
        // 4. A redirect to a private literal.
        (
            "http://p4.test",
            vec![
                ScriptedServer::start(vec![("/a", times(2, || redirect(&target)))]).await,
                local,
            ],
        ),
        // 5. A redirect loop on a granted site.
        (
            "http://p5.test",
            vec![
                ScriptedServer::start(vec![
                    ("/a", times(12, || redirect("/b"))),
                    ("/b", times(12, || redirect("/a"))),
                ])
                .await,
            ],
        ),
        // 6. Deny on the gate's card.
        (
            "http://p6.test",
            vec![ScriptedServer::start(vec![("/a", times(2, || text_page("a")))]).await],
        ),
    ];
    let answers: [&[ApprovalAnswer]; 6] = [&[once], &[once, once], &[once], &[once], &[], &[deny]];

    let dir = tempfile::tempdir().unwrap();
    let mut turns = vec![
        script(&tool_call_sse("propose_extension", &json!({"name": COPY}))),
        script(HELLO),
    ];
    for (origin, _) in &scenarios {
        for tool in [TOOL, COPY_TOOL] {
            let url = format!("{origin}/a");
            turns.push(script(&tool_call_sse(tool, &json!({"url": url}))));
            turns.push(script(HELLO));
        }
    }
    let model = ScriptedServer::start(vec![("/v1/messages", turns)]).await;
    let mut cfg = test_config(dir.path(), &model.origin());
    for (origin, servers) in &scenarios {
        cfg.origin_rewrites
            .push((origin.to_string(), servers[0].origin()));
    }
    cfg.origin_rewrites
        .push(("http://o3.test".into(), scenarios[2].1[1].origin()));
    let app: Arc<App> = App::new(AppConfig::new(cfg, RecordingPlatform::new()));
    // The chat is open, as when the cards are answered there: with no UI, a call parked on its
    // card would be closed at once (`pidroid_core::app` "Waiting on the user").
    app.set_ui_visible(true);
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);

    // Proposed and installed as any extension.
    write_draft(dir.path());
    within("propose", app.submit_text("propose it", vec![]))
        .await
        .unwrap();
    let mut rx = app.watch_inbox();
    let inbox = within("the card", rx.wait_for(|i| i.extensions.len() == 1))
        .await
        .unwrap()
        .clone();
    let card = inbox.extensions[0].clone();
    drop(rx);
    within("install", app.answer_extension_proposal(card.id, true))
        .await
        .unwrap();
    let mut rx = app.watch_inbox();
    within("installed", rx.wait_for(|i| i.extensions.is_empty()))
        .await
        .unwrap();
    drop(rx);

    for origin in ["http://p3.test", "http://p4.test", "http://p5.test"] {
        grant_site(&app, origin).await;
    }
    let mut runs = Vec::new();
    for (i, ((origin, servers), answers)) in scenarios.into_iter().zip(answers).enumerate() {
        let servers = Servers(servers);
        let url = format!("{origin}/a");
        let builtin = run(&app, TOOL, &url, answers, &servers, &format!("b{i}")).await;
        let copy = run(&app, COPY_TOOL, &url, answers, &servers, &format!("c{i}")).await;
        assert_eq!(copy, builtin, "scenario {}", i + 1);
        runs.push((builtin, servers));
    }

    // What the built-in did, scenario by scenario.
    let page = |origin: &str, url: &str| -> Vec<(&'static str, String)> {
        vec![
            ("origin", origin.to_string()),
            ("method", "GET".to_string()),
            ("url", url.to_string()),
        ]
    };
    let card = |origin: &str, url: &str, local: bool| -> CardShape {
        (
            TOOL.to_string(),
            format!("net:{origin}"),
            page(origin, url),
            local,
            !local,
            true,
        )
    };
    let p = |s: &[&str]| s.iter().map(|x| x.to_string()).collect::<Vec<_>>();
    // 1. The plain page.
    let (r, _) = &runs[0];
    assert_eq!(
        r.cards,
        vec![card("http://p1.test", "http://p1.test/a", false)]
    );
    assert_eq!(r.seen, vec![vec![p(&[])], vec![p(&["/a"])]]);
    assert_eq!(r.result, "HTTP 200 http://p1.test/a (text/plain)\na");
    // 2. The same-origin redirect.
    let (r, _) = &runs[1];
    assert_eq!(
        r.cards,
        vec![
            card("http://p2.test", "http://p2.test/a", false),
            card("http://p2.test", "http://p2.test/b", false),
        ]
    );
    assert_eq!(
        r.seen,
        vec![vec![p(&[])], vec![p(&["/a"])], vec![p(&["/a", "/b"])]]
    );
    assert_eq!(r.result, "HTTP 200 http://p2.test/b (text/plain)\nb");
    // 3. The cross-origin redirect: nothing reaches the other origin before Allow.
    let (r, _) = &runs[2];
    assert_eq!(
        r.cards,
        vec![card("http://o3.test", "http://o3.test/x", false)]
    );
    assert_eq!(
        r.seen,
        vec![vec![p(&["/a"]), p(&[])], vec![p(&["/a"]), p(&["/x"])]]
    );
    assert_eq!(r.result, "HTTP 200 http://o3.test/x (text/plain)\nother");
    // 4. The private literal: a local-network card with no site option.
    let (r, _) = &runs[3];
    assert_eq!(r.cards, vec![card(&local_origin, &target, true)]);
    assert!(
        r.descriptions[0]
            .starts_with("This redirect goes to a device on your local network (127.0.0.1). "),
        "{}",
        r.descriptions[0]
    );
    assert_eq!(
        r.seen,
        vec![vec![p(&["/a"]), p(&[])], vec![p(&["/a"]), p(&["/x"])]]
    );
    assert_eq!(r.result, format!("HTTP 200 {target} (text/plain)\nlocal"));
    // 5. The redirect loop: egress's limit.
    let (r, _) = &runs[4];
    assert!(r.cards.is_empty());
    assert_eq!(
        r.seen,
        vec![vec![(0..11)
            .map(|i| if i % 2 == 0 { "/a" } else { "/b" }.to_string())
            .collect::<Vec<_>>()]]
    );
    assert!(
        r.result.starts_with("Network: more than 10 redirects"),
        "{}",
        r.result
    );
    // 6. Deny.
    let (r, _) = &runs[5];
    assert_eq!(
        r.cards,
        vec![card("http://p6.test", "http://p6.test/a", false)]
    );
    // The gate's refusal, as the harness reports a blocked call.
    assert!(
        r.result.contains(
            "Tool call blocked: CapabilityDenied: Denied by the user: net:http://p6.test"
        ),
        "{}",
        r.result
    );
    assert_eq!(r.seen, vec![vec![p(&[])], vec![p(&[])]]);
    within("shut down", app.shutdown()).await.unwrap();
}
