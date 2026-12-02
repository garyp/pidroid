//! The web-fetch built-in (plan 1d Task 8): `web_fetch` GETs a URL through Rust's egress (the
//! `net:` grant, the SSRF filter, redirects re-checked on every hop) and returns its text, HTML
//! converted by Rust's `html_text` in the converter's child process (html2text; Task 8b). The page
//! is served by a second `ScriptedServer`, with the page's origin rewritten to it (loopback, Ruling 8).

mod common;
mod html_cases;

use std::path::Path;
use std::time::{Duration, Instant};

use common::{net, test_config, tool_details};
use pidroid_core::agent::{Agent, AgentConfig, AgentError, SubmitOutcome};
use pidroid_core::broker::capability::{card_fields, Mode};
use pidroid_core::broker::{ApprovalAnswer, GrantScope, GrantSpec, Target};
use pidroid_core::html_text::{CONVERT_TIMEOUT, TOO_COMPLEX};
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

/// Runs one turn per call in order, each answered without parking, each within `max`;
/// returns the results.
async fn answered(agent: &Agent, n: usize, max: Duration) -> Vec<String> {
    for i in 0..n {
        let started = Instant::now();
        let outcome = within("submit", agent.submit("fetch", &format!("r{i}"), None))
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
/// that call fetch the page: the tool passes its `Context` as `pidroidContext`, and the shim
/// names the call by the lease token the gate bound to it.
#[tokio::test]
async fn once_lease_covers_web_fetch() {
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
    let outcome = within("submit", agent.submit("fetch it", "r1", None))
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
    let outcome = within("submit", agent.submit("fetch it", "r1", None))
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

/// F15 and Task 8b: the whole fetched body is converted, up to the largest `maxBytes` (4 MiB),
/// in the converter's child process, with no CPU budget trip (the runtime is never replaced).
#[tokio::test]
async fn html_whole_body_converted() {
    let dir = tempfile::tempdir().unwrap();
    // Markup-heavy rows with a little text, so the text of all 4 MiB stays under the output
    // budget (bytes and lines), then a last paragraph at the very end of the body.
    let end = "<p>THE END</p>";
    let mut html = String::from("<html><body>");
    let mut i = 0;
    let mut last = 0;
    while html.len() < 4 * 1024 * 1024 - 200 {
        if i % 256 == 0 {
            html.push_str(&format!("<p>row {i}</p>"));
            last = i;
        }
        html.push_str(r#"<span class="row"><a name="a"><b></b><i></i></a><em></em></span>"#);
        html.push('\n');
        i += 1;
    }
    html.push_str(end);
    assert!(html.len() <= 4 * 1024 * 1024);
    let call = tool_call_sse(
        "web_fetch",
        &json!({"url": format!("{PAGE}/a"), "maxBytes": 4 * 1024 * 1024}),
    );
    let model = model(&[call]).await;
    let pages = ScriptedServer::start(vec![(
        "/a",
        vec![page("text/html", html.clone().into_bytes())],
    )])
    .await;
    let agent = start(config(dir.path(), &model, &pages)).await;
    allow_always(&agent, PAGE);
    let results = answered(&agent, 1, Duration::from_secs(30)).await;
    let text = &results[0];
    let tail = &text[text.len().saturating_sub(300)..];
    assert!(
        text.starts_with("HTTP 200 http://page.test/a (text/html)\nrow 0"),
        "{tail:?}"
    );
    assert!(text.ends_with("\nTHE END"), "{} {tail:?}", text.len());
    assert!(
        last > 60_000 && text.contains(&format!("\nrow {last}\n")),
        "{tail:?}"
    );
    let details = tool_details(&agent).await;
    assert_eq!(details[0]["bytes"], html.len());
    assert_eq!(details[0]["truncated"], false);
    assert!(!agent.debug_runtime_restarted().await);
    within("close", agent.close()).await.unwrap();
}

/// Hostile 4 MiB pages (the spike's worst shapes; tests/html_text.rs `hostile`): an attribute
/// flood behind a misread tag, 700k nested `<div>`s, deep quotes around `pre` line breaks and a
/// `<p>x` flood. The converter's process is killed at its deadline or runs out of its address
/// space; each call answers within the deadline plus a margin with the short error, the runtime
/// is never restarted, and an ordinary page after them converts.
#[tokio::test]
async fn hostile_html_bounded() {
    let dir = tempfile::tempdir().unwrap();
    let mut bodies: Vec<String> = html_cases::hostile(4 * 1024 * 1024)
        .into_iter()
        .map(|(_, b)| b)
        .collect();
    bodies.push("<h1>Fine</h1><p>after".to_string());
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
    const PATHS: [&str; 5] = ["/0", "/1", "/2", "/3", "/4"];
    let routes = bodies
        .iter()
        .enumerate()
        .map(|(i, b)| (PATHS[i], vec![page("text/html", b.clone().into_bytes())]))
        .collect();
    let pages = ScriptedServer::start(routes).await;
    let agent = start(config(dir.path(), &model, &pages)).await;
    allow_always(&agent, PAGE);
    // The deadline, plus the model's turn and a 4 MiB fetch in a debug build.
    let max = CONVERT_TIMEOUT + Duration::from_secs(4);
    let results = answered(&agent, n, max).await;
    for (i, r) in results.iter().enumerate().take(n - 1) {
        assert_eq!(
            r,
            &format!("HTTP 200 {PAGE}/{i} (text/html)\n{TOO_COMPLEX}"),
            "{i}"
        );
    }
    assert_eq!(
        results[n - 1],
        format!("HTTP 200 {PAGE}/{} (text/html)\n# Fine\n\nafter", n - 1)
    );
    let details = tool_details(&agent).await;
    assert_eq!(details[0]["bytes"], bodies[0].len());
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

/// One turn: the model calls `request_grant` for `url`'s page, then `web_fetch fetched`, then
/// answers hello.
async fn grant_then_fetch_model(url: &str, fetched: &str) -> ScriptedServer {
    let grant = tool_call_sse(
        "request_grant",
        &json!({
            "capability": {"kind": "net", "origin": PAGE, "url": url},
            "reason": "read the page",
        }),
    );
    // A second tool use id for the same turn.
    let fetch = fetch_call(fetched).replace("toolu_1", "toolu_2");
    ScriptedServer::start(vec![(
        "/v1/messages",
        vec![script(&grant), script(&fetch), script(HELLO)],
    )])
    .await
}

/// Parks on the turn's one card, answers it `answer` and resumes; no card is left.
async fn answer_the_card(agent: &Agent, answer: ApprovalAnswer) {
    let outcome = within("submit", agent.submit("read it", "r1", None))
        .await
        .unwrap();
    assert_eq!(outcome, SubmitOutcome::Parked);
    let pending = agent.approvals().pending().unwrap();
    assert_eq!(pending.len(), 1, "{pending:?}");
    agent
        .approvals()
        .answer(&pending[0].id, answer)
        .await
        .unwrap();
    within("resume", agent.resume()).await.unwrap();
    assert!(agent.approvals().pending().unwrap().is_empty());
}

/// The owner's report: `request_grant` for a page, approved, then `web_fetch` of that same
/// page. One card only: the grant covers the fetch of the same URL.
#[tokio::test]
async fn request_grant_page_then_fetch_asks_once() {
    let dir = tempfile::tempdir().unwrap();
    let url = format!("{PAGE}/a");
    let model = grant_then_fetch_model(&url, &url).await;
    let pages = ScriptedServer::start(vec![("/a", vec![page("text/plain", b"a".to_vec())])]).await;
    let agent = start(config(dir.path(), &model, &pages)).await;
    answer_the_card(&agent, ApprovalAnswer::Allow(GrantScope::OneHour)).await;
    let results = tool_results(&agent).await;
    assert_eq!(
        results,
        vec![
            "The user answered. Retry the original call. If they allowed only that page, other \
             URLs still need approval."
                .to_string(),
            "HTTP 200 http://page.test/a (text/plain)\na".to_string(),
        ]
    );
    assert_eq!(pages.requests().len(), 1);
    within("close", agent.close()).await.unwrap();
}

/// "Allow this site" on the `request_grant` card covers another page of the site.
#[tokio::test]
async fn request_grant_site_covers_other_pages() {
    let dir = tempfile::tempdir().unwrap();
    let model = grant_then_fetch_model(&format!("{PAGE}/a"), &format!("{PAGE}/b")).await;
    let pages = ScriptedServer::start(vec![("/b", vec![page("text/plain", b"b".to_vec())])]).await;
    let agent = start(config(dir.path(), &model, &pages)).await;
    answer_the_card(&agent, ApprovalAnswer::AllowSite(GrantScope::Always)).await;
    let results = tool_results(&agent).await;
    assert_eq!(
        results.last().unwrap(),
        "HTTP 200 http://page.test/b (text/plain)\nb"
    );
    let paths: Vec<String> = pages.requests().into_iter().map(|r| r.path).collect();
    assert_eq!(paths, vec!["/b"]);
    within("close", agent.close()).await.unwrap();
}

/// "Allow this site", once: a same-site redirect is followed (unlike a page answer,
/// `same_origin_redirect_after_once`).
#[tokio::test]
async fn site_once_covers_same_origin_redirect() {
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
    answer_the_card(&agent, ApprovalAnswer::AllowSite(GrantScope::Once)).await;
    let results = tool_results(&agent).await;
    assert_eq!(
        results.last().unwrap(),
        "HTTP 200 http://page.test/b (text/plain)\nb"
    );
    let paths: Vec<String> = pages.requests().into_iter().map(|r| r.path).collect();
    assert_eq!(paths, vec!["/a", "/b"]);
    within("close", agent.close()).await.unwrap();
}

/// Review Focus 1: a site grant never covers a redirect to another origin: the hop is refused
/// before any byte goes there, and no card appears.
#[tokio::test]
async fn site_grant_does_not_cover_other_origin_redirect() {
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
    answer_the_card(&agent, ApprovalAnswer::AllowSite(GrantScope::Always)).await;
    let results = tool_results(&agent).await;
    let expected = format!("CapabilityRequired: net:{}", other.origin());
    assert!(results[0].starts_with(&expected), "{}", results[0]);
    assert!(other.requests().is_empty());
    assert_eq!(pages.requests().len(), 1);
    within("close", agent.close()).await.unwrap();
}
