//! The web-fetch built-in (plan 1d Task 8): `web_fetch` GETs a URL through Rust's egress (the
//! `net:` grant, the SSRF filter, redirects re-checked on every hop) and returns its text, HTML
//! converted in Rust (`html_text`, html5ever and html2text) off the QuickJS thread (F15). The page
//! is served by a second `ScriptedServer`, with the page's origin rewritten to it (loopback, Ruling 8).

mod common;

use std::path::Path;
use std::time::{Duration, Instant};

use common::{net, test_config};
use pidroid_core::agent::{Agent, AgentConfig, AgentError, SubmitOutcome};
use pidroid_core::broker::capability::{card_fields, Mode};
use pidroid_core::broker::{ApprovalAnswer, GrantScope, GrantSpec, Target};
use serde_json::{json, Value};
use test_support::{ScriptedServer, Step};

const HELLO: &str = include_str!("fixtures/anthropic_hello.sse");
/// `web_fetch {url: "http://page.test/a"}`.
const TOOL_WEB_FETCH: &str = include_str!("fixtures/anthropic_tool_web_fetch.sse");
/// The page's origin, rewritten to the page server.
const PAGE: &str = "http://page.test";

/// A fixture as one `Chunk` per SSE event, then `End`.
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

/// A `web_fetch` call of `url`.
fn fetch_call(url: &str) -> String {
    tool_call_sse("web_fetch", &json!({ "url": url }))
}

/// The model server: each of `calls` answered by the hello fixture.
async fn model(calls: &[String]) -> ScriptedServer {
    let scripts = calls
        .iter()
        .flat_map(|c| [script(c), script(HELLO)])
        .collect();
    ScriptedServer::start(vec![("/v1/messages", scripts)]).await
}

/// A page response: `content_type`, then `body`.
fn page(content_type: &str, body: Vec<u8>) -> Vec<Step> {
    vec![
        Step::Header("content-type", content_type.to_string()),
        Step::Chunk(body),
        Step::End,
    ]
}

async fn within<T>(what: &str, f: impl std::future::Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(60), f)
        .await
        .unwrap_or_else(|_| panic!("{what} did not finish within 60 s"))
}

/// The test config with `PAGE` rewritten to `pages` too.
fn config(dir: &Path, model: &ScriptedServer, pages: &ScriptedServer) -> AgentConfig {
    let mut cfg = test_config(dir, &model.origin());
    cfg.origin_rewrites.push((PAGE.into(), pages.origin()));
    cfg
}

async fn start(cfg: AgentConfig) -> Agent {
    within("start", async {
        loop {
            match Agent::start(cfg.clone()).await {
                Err(AgentError::DataDirLocked) => {
                    tokio::time::sleep(Duration::from_millis(20)).await
                }
                res => return res.unwrap(),
            }
        }
    })
    .await
}

/// Grants `net:<origin>` always, as the user's "Always" would.
fn allow_always(agent: &Agent, origin: &str) {
    agent
        .grants()
        .set(GrantSpec {
            capability: net(origin),
            target: Target::Any,
            mode: Mode::Allow,
            scope: GrantScope::Always,
        })
        .unwrap();
}

async fn tool_results(agent: &Agent) -> Vec<String> {
    let out = agent
        .debug_call("agent", "debugToolResults", "[]")
        .await
        .unwrap();
    serde_json::from_str(&out).unwrap()
}

async fn tool_details(agent: &Agent) -> Vec<Value> {
    let out = agent
        .debug_call("agent", "debugToolDetails", "[]")
        .await
        .unwrap();
    serde_json::from_str(&out).unwrap()
}

/// Runs one turn per call in order, each answered without parking, each within `max`;
/// returns the results.
async fn answered(agent: &Agent, n: usize, max: Duration) -> Vec<String> {
    for i in 0..n {
        let started = Instant::now();
        let outcome = within("submit", agent.submit("fetch", &format!("r{i}")))
            .await
            .unwrap();
        assert_eq!(outcome, SubmitOutcome::Answered, "call {i}");
        assert!(
            started.elapsed() < max,
            "call {i} took {:?}",
            started.elapsed()
        );
    }
    assert!(agent.approvals().pending().unwrap().is_empty());
    tool_results(agent).await
}

/// The first `web_fetch` parks on a card for `net:` with the exact GET; `Allow(Once)` lets
/// that call fetch the page.
#[tokio::test]
async fn fetch_after_approval() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![(
        "/v1/messages",
        vec![script(TOOL_WEB_FETCH), script(HELLO)],
    )])
    .await;
    let pages = ScriptedServer::start(vec![(
        "/a",
        vec![page(
            "text/html; charset=utf-8",
            b"<p>Hello <b>web</b></p>".to_vec(),
        )],
    )])
    .await;
    let agent = start(config(dir.path(), &model, &pages)).await;
    let outcome = within("submit", agent.submit("fetch it", "r1"))
        .await
        .unwrap();
    assert_eq!(outcome, SubmitOutcome::Parked);
    assert!(
        pages.requests().is_empty(),
        "nothing is fetched before the answer"
    );
    let pending = agent.approvals().pending().unwrap();
    assert_eq!(pending.len(), 1, "{pending:?}");
    assert_eq!(pending[0].tool, "web_fetch");
    assert!(pending[0].once_allowed);
    let fields: Vec<(&str, String)> = card_fields(&pending[0].request);
    assert_eq!(
        fields,
        vec![
            ("origin", PAGE.to_string()),
            ("method", "GET".to_string()),
            ("url", format!("{PAGE}/a")),
        ]
    );
    agent
        .approvals()
        .answer(&pending[0].id, ApprovalAnswer::Allow(GrantScope::Once))
        .await
        .unwrap();
    let wake = within("resume", agent.resume()).await.unwrap();
    assert!(!wake.active, "{wake:?}");
    let results = tool_results(&agent).await;
    assert_eq!(
        results.last().unwrap(),
        "HTTP 200 http://page.test/a (text/html)\nHello web"
    );
    let details = tool_details(&agent).await;
    assert_eq!(
        details.last().unwrap(),
        &json!({
            "status": 200,
            "statusText": "200",
            "url": "http://page.test/a",
            "contentType": "text/html",
            "bytes": 23,
            "truncated": false,
            "_pidroid": {"ext": "web-fetch", "ver": "1.0.0"},
        })
    );
    let reqs = pages.requests();
    assert_eq!(reqs.len(), 1);
    assert_eq!(
        (reqs[0].method.as_str(), reqs[0].path.as_str()),
        ("GET", "/a")
    );
    // The lease ended with the call: a second fetch of the same URL asks again.
    assert!(agent.approvals().pending().unwrap().is_empty());
    within("close", agent.close()).await.unwrap();
}

/// Review Focus 3: a granted page redirecting to another origin is refused there, before any
/// byte goes to it, as an error result naming the capability; no second card appears.
#[tokio::test]
async fn redirect_to_other_origin_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let other = ScriptedServer::start(vec![("/x", vec![page("text/plain", b"no".to_vec())])]).await;
    let model = model(&[fetch_call(&format!("{PAGE}/a"))]).await;
    let pages = ScriptedServer::start(vec![(
        "/a",
        vec![vec![
            Step::Redirect(302, format!("{}/x", other.origin())),
            Step::End,
        ]],
    )])
    .await;
    let agent = start(config(dir.path(), &model, &pages)).await;
    allow_always(&agent, PAGE);
    let results = answered(&agent, 1, Duration::from_secs(30)).await;
    let expected = format!("CapabilityRequired: net:{}", other.origin());
    assert!(results[0].starts_with(&expected), "{}", results[0]);
    assert!(other.requests().is_empty());
    assert_eq!(pages.requests().len(), 1);
    within("close", agent.close()).await.unwrap();
}

/// Review Focus 3: a granted hostname that resolves to a private address is blocked by the
/// SSRF filter.
#[tokio::test]
async fn private_address_blocked() {
    let dir = tempfile::tempdir().unwrap();
    let model = model(&[fetch_call("http://private.test/a")]).await;
    let pages = ScriptedServer::start(vec![]).await;
    let mut cfg = config(dir.path(), &model, &pages);
    cfg.debug_dns_overrides = vec![("private.test".into(), "10.0.0.1".parse().unwrap())];
    let agent = start(cfg).await;
    allow_always(&agent, "http://private.test");
    let results = answered(&agent, 1, Duration::from_secs(30)).await;
    assert!(results[0].starts_with("SsrfBlocked"), "{}", results[0]);
    within("close", agent.close()).await.unwrap();
}

/// 1a Ruling B3: `Allow(Once)` covers the exact URL only, so even a same-origin redirect needs a
/// new grant; it is refused without a card.
#[tokio::test]
async fn same_origin_redirect_after_once() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![(
        "/v1/messages",
        vec![script(TOOL_WEB_FETCH), script(HELLO)],
    )])
    .await;
    let pages = ScriptedServer::start(vec![
        (
            "/a",
            vec![vec![Step::Redirect(302, "/b".into()), Step::End]],
        ),
        ("/b", vec![page("text/plain", b"b".to_vec())]),
    ])
    .await;
    let agent = start(config(dir.path(), &model, &pages)).await;
    let outcome = within("submit", agent.submit("fetch it", "r1"))
        .await
        .unwrap();
    assert_eq!(outcome, SubmitOutcome::Parked);
    let pending = agent.approvals().pending().unwrap();
    agent
        .approvals()
        .answer(&pending[0].id, ApprovalAnswer::Allow(GrantScope::Once))
        .await
        .unwrap();
    within("resume", agent.resume()).await.unwrap();
    let results = tool_results(&agent).await;
    let last = results.last().unwrap();
    assert!(
        last.starts_with(&format!("CapabilityRequired: net:{PAGE}")),
        "{last}"
    );
    assert!(agent.approvals().pending().unwrap().is_empty());
    let paths: Vec<String> = pages.requests().into_iter().map(|r| r.path).collect();
    assert_eq!(paths, vec!["/a"]);
    within("close", agent.close()).await.unwrap();
}

/// F15: of a 4 MiB HTML page, only the first 512 KiB is converted, with no CPU budget trip (the
/// runtime is never replaced), and the text says so.
#[tokio::test]
async fn html_conversion_bounded() {
    let dir = tempfile::tempdir().unwrap();
    // Markup-heavy rows with a little text, so the whole 512 KiB is converted (the text stays
    // under the output budget).
    let mut html = String::from("<html><body>");
    let mut i = 0;
    while html.len() < 4 * 1024 * 1024 {
        if i % 64 == 0 {
            html.push_str(&format!("<p>row {i}</p>"));
        }
        html.push_str(r#"<span class="row"><a name="a"><b></b><i></i></a><em></em></span>"#);
        html.push('\n');
        i += 1;
    }
    html.truncate(4 * 1024 * 1024);
    let call = tool_call_sse(
        "web_fetch",
        &json!({"url": format!("{PAGE}/a"), "maxBytes": 4 * 1024 * 1024}),
    );
    let model = model(&[call]).await;
    let pages =
        ScriptedServer::start(vec![("/a", vec![page("text/html", html.into_bytes())])]).await;
    let agent = start(config(dir.path(), &model, &pages)).await;
    allow_always(&agent, PAGE);
    let results = answered(&agent, 1, Duration::from_secs(30)).await;
    let text = &results[0];
    let tail = &text[text.len().saturating_sub(300)..];
    assert!(
        text.starts_with("HTTP 200 http://page.test/a (text/html)\nrow 0"),
        "{tail:?}"
    );
    assert!(
        text.ends_with("\n\n[HTML cut at 512 KiB]"),
        "{} {tail:?}",
        text.len()
    );
    // Rows past the first 512 KiB are not there; rows before it are.
    assert!(text.contains("row 6400\n"), "{text}");
    assert!(!text.contains("row 64000\n"));
    let details = tool_details(&agent).await;
    assert_eq!(details[0]["bytes"], 4 * 1024 * 1024);
    assert_eq!(details[0]["truncated"], false);
    assert!(!agent.debug_runtime_restarted().await);
    within("close", agent.close()).await.unwrap();
}

/// Hostile pages (the lessons of Task 7 and the Task 8 review), converted in Rust (`html_text`):
/// 100,000 nested `<div>`s and `<ol><li>`s (a tree builder's scope checks are quadratic in the
/// depth), misnested `<b><i>` and distinct `<b a=N>` floods (formatting-element reconstruction),
/// a table flood, a 1 MiB attribute, 40 KB tag names, 130-character names 256 deep then text (the
/// JS converter's review probe), a `<hr>` flood, a `<` flood, and (second review) a tag with
/// ~100k attributes, deep quotes and lists around `pre` line breaks, and `<script/>`, and (third
/// review) the same attribute flood behind tags `limit_tags` misreads, which the tokenizing
/// deadline cuts. Each answers promptly, within the output budget, with no runtime restart.
#[tokio::test]
async fn hostile_html_bounded() {
    let dir = tempfile::tempdir().unwrap();
    let k = 512 * 1024;
    let fill = |s: &str| s.repeat(k / s.len());
    let attrs_after = |prefix: &str| {
        let mut x = String::from(prefix);
        let mut i = 0u32;
        while x.len() < k - 10 {
            for d in [1, 26, 676, 17576] {
                x.push((b'a' + (i / d % 26) as u8) as char);
            }
            x.push(' ');
            i += 1;
        }
        x
    };
    let attrs = || attrs_after("<div ");
    let bodies = [
        "<div>".repeat(100_000) + "deep",
        "<ol><li>".repeat(100_000) + "deep",
        fill("<b><i>x</b></i>"),
        (0..30_000)
            .map(|i| format!("<b a={i}><i>x"))
            .collect::<String>(),
        fill("<table><tr><td>x"),
        format!(r#"<div title="{}">x</div>"#, "a".repeat(1024 * 1024)),
        format!("<{}>x", "a".repeat(40_000)).repeat(12),
        format!("<{}>", "a".repeat(130)).repeat(256) + &"hello world ".repeat(10),
        fill("&amp;&#x27;"),
        fill("<hr>"),
        fill("<"),
        // Review 2: ~100k distinct attributes in one tag (html5ever checks each new attribute
        // against the tag's earlier ones), closed and unterminated.
        attrs() + ">x",
        attrs(),
        // Review 2: prefixing containers around `pre` line breaks (each line repeats every
        // prefix): 127 nested quotes, 63 nested lists.
        "<blockquote>".repeat(127) + "<pre>" + &fill("a\n"),
        "<ol><li>".repeat(63) + "<pre>" + &fill("a\n"),
        // Review 2: a self-closing `<script/>` still has content, which is dropped.
        format!("<script/>{}</script><p>shown", "secret ".repeat(1000)),
        // Review 3: tags `limit_tags` misreads, so the flood reaches the tokenizer, which stops
        // at its deadline: an `=` starting an unquoted value, a tag in a comment, in raw text.
        attrs_after(r#"<a b= ="x><div c=">" "#) + ">x",
        attrs_after(r#"<!-- <a b=" --><div c=">" "#) + ">x",
        attrs_after(r#"<script><a b="</script><div c=">" "#) + ">x",
    ];
    let n = bodies.len();
    let calls: Vec<String> = (0..n)
        .map(|i| {
            tool_call_sse(
                "web_fetch",
                &json!({"url": format!("{PAGE}/{i}"), "maxBytes": 4 * 1024 * 1024}),
            )
        })
        .collect();
    let model = model(&calls).await;
    // Routes need `'static` paths.
    const PATHS: [&str; 19] = [
        "/0", "/1", "/2", "/3", "/4", "/5", "/6", "/7", "/8", "/9", "/10", "/11", "/12", "/13",
        "/14", "/15", "/16", "/17", "/18",
    ];
    let routes = bodies
        .iter()
        .enumerate()
        .map(|(i, b)| (PATHS[i], vec![page("text/html", b.clone().into_bytes())]))
        .collect();
    let pages = ScriptedServer::start(routes).await;
    let agent = start(config(dir.path(), &model, &pages)).await;
    allow_always(&agent, PAGE);
    // Per page: the conversion stops at its 1.5 s deadline, plus a debug build's html2text.
    let results = answered(&agent, n, Duration::from_secs(20)).await;
    for (i, r) in results.iter().enumerate() {
        assert!(
            r.starts_with(&format!("HTTP 200 {PAGE}/{i} (text/html)")),
            "{i}: {:?}",
            &r[..80.min(r.len())]
        );
        assert!(r.len() <= 64 * 1024, "{i}: {}", r.len());
    }
    let tail = |r: &str| r[r.len().saturating_sub(200)..].to_string();
    for i in [0, 1] {
        assert!(
            results[i].contains("deep") && results[i].contains("[HTML nested too deeply"),
            "{i}: {:?}",
            tail(&results[i])
        );
    }
    assert!(results[2].contains("xxxx"), "{:?}", tail(&results[2]));
    assert!(results[3].contains("xxxx"), "{:?}", tail(&results[3]));
    assert!(results[4].contains("x x x"), "{:?}", tail(&results[4]));
    // The attribute is past the first 512 KiB: no text, only the cut note.
    assert!(
        results[5].ends_with("[HTML cut at 512 KiB]"),
        "{:?}",
        tail(&results[5])
    );
    assert!(results[6].contains("x"), "{:?}", tail(&results[6]));
    assert!(
        results[7].contains("hello world"),
        "{:?}",
        tail(&results[7])
    );
    assert!(results[8].contains("&'&'&'"));
    assert!(results[9].contains("---"));
    assert!(results[10].contains("<<<<") && results[10].contains("[output cut at 64 KB]"));
    assert!(results[11].ends_with("\nx"), "{:?}", tail(&results[11]));
    assert!(results[13].contains("> > > a"), "{:?}", tail(&results[13]));
    assert!(results[14].contains("a\n"), "{:?}", tail(&results[14]));
    assert!(
        results[15].ends_with("\nshown") && !results[15].contains("secret"),
        "{:?}",
        tail(&results[15])
    );
    for (i, r) in results.iter().enumerate().skip(16) {
        assert!(
            r.contains("[page cut: conversion time limit reached]"),
            "{i}: {:?}",
            tail(r)
        );
    }
    assert!(!agent.debug_runtime_restarted().await);
    within("close", agent.close()).await.unwrap();
}

/// A type that is not text is only counted.
#[tokio::test]
async fn binary_not_shown() {
    let dir = tempfile::tempdir().unwrap();
    let model = model(&[fetch_call(&format!("{PAGE}/a"))]).await;
    let pages = ScriptedServer::start(vec![("/a", vec![page("image/png", vec![0x89; 100])])]).await;
    let agent = start(config(dir.path(), &model, &pages)).await;
    allow_always(&agent, PAGE);
    let results = answered(&agent, 1, Duration::from_secs(30)).await;
    assert_eq!(
        results[0],
        "HTTP 200 http://page.test/a (image/png)\n[100 bytes of image/png not shown]"
    );
    within("close", agent.close()).await.unwrap();
}

/// HTML is converted in Rust (`html_text`): headings marked, entities decoded, scripts dropped,
/// links followed by their URL; a declared charset other than UTF-8 is noted. A plain-text body
/// goes as-is, cut at `maxBytes`.
#[tokio::test]
async fn html_converted_in_rust() {
    let dir = tempfile::tempdir().unwrap();
    let calls = [
        fetch_call(&format!("{PAGE}/a")),
        tool_call_sse(
            "web_fetch",
            &json!({"url": format!("{PAGE}/t"), "maxBytes": 5}),
        ),
    ];
    let model = model(&calls).await;
    let pages = ScriptedServer::start(vec![
        (
            "/a",
            vec![page(
                "text/html; charset=ISO-8859-1",
                b"<h1>Hi &amp; bye</h1><script>x()</script><p><a href=\"https://e.x/\">see</a>"
                    .to_vec(),
            )],
        ),
        ("/t", vec![page("text/plain", b"0123456789".to_vec())]),
    ])
    .await;
    let agent = start(config(dir.path(), &model, &pages)).await;
    allow_always(&agent, PAGE);
    let results = answered(&agent, 2, Duration::from_secs(30)).await;
    assert_eq!(
        results[0],
        "HTTP 200 http://page.test/a (text/html)\n# Hi & bye\n\nsee [https://e.x/]\n\n\
         [decoded as UTF-8; page declares iso-8859-1]"
    );
    assert!(!results[0].contains("x()"), "{}", results[0]);
    assert_eq!(
        results[1],
        "HTTP 200 http://page.test/t (text/plain)\n01234\n\n[body cut at 5 bytes]"
    );
    let details = tool_details(&agent).await;
    assert_eq!(details[1]["bytes"], 5);
    assert_eq!(details[1]["truncated"], true);
    within("close", agent.close()).await.unwrap();
}
