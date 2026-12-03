//! The web-fetch built-in (plan 1d Task 8): `web_fetch` GETs a URL through Rust's egress (the
//! `net:` grant, the SSRF filter, redirects re-checked on every hop) and returns its text, HTML
//! converted by Rust's `html_text` in the converter's child process (html2text; Task 8b). The page
//! is served by a second `ScriptedServer`, with the page's origin rewritten to it (loopback, Ruling 8).

mod common;
mod html_cases;

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use common::{net, test_config, tool_details};
use pidroid_core::agent::{Agent, AgentConfig, AgentError, SubmitOutcome};
use pidroid_core::broker::capability::{card_fields, Defaults, Mode};
use pidroid_core::broker::{
    ApprovalAnswer, ApprovalChannel, Broker, GrantScope, GrantSpec, PendingApproval, SystemClock,
    Target,
};
use pidroid_core::html_text::{CONVERT_TIMEOUT, TOO_COMPLEX};
use pidroid_core::policy::{NoticeKind, PolicyStore};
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
/// that call fetch the page: the tool passes its call's signal (`context.abortSignal`), and the
/// shim names the call by the lease token the stamped run bound to that signal.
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

/// "Allow this site", once: a same-site redirect is followed with no second card (unlike a
/// page answer, `page_once_redirect_asks_for_hop`).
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

// ---- Single-path approvals: every redirect hop asks on the in-chat card ----
//
// Plan 2c Task 5: `web_fetch` follows redirects with the standard `fetch` (egress's follow
// loop), so a hop's card is asked from inside the host call, while the call runs. The call's
// task is then blocked on the card, so a `submit` returns `Parked` (Task 6, `isParked`); a
// `resume` still waits for the answer (Task 7 makes it count as waiting on the user), so these
// tests answer the cards of a resumed turn concurrently.

/// Another origin, rewritten to its own server.
const OTHER: &str = "http://other.test";

/// The `CapabilityRequired` notices in the Inbox.
fn capability_notices(agent: &Agent) -> usize {
    agent
        .notices()
        .unwrap()
        .iter()
        .filter(|n| n.kind == NoticeKind::CapabilityRequired)
        .count()
}

/// The one pending approval.
fn the_card(agent: &Agent) -> PendingApproval {
    let pending = agent.approvals().pending().unwrap();
    assert_eq!(pending.len(), 1, "{pending:?}");
    pending.into_iter().next().unwrap()
}

/// The fields of the card for a GET of `url` on `origin`.
fn page_fields(origin: &str, url: &str) -> Vec<(&'static str, String)> {
    vec![
        ("origin", origin.to_string()),
        ("method", "GET".to_string()),
        ("url", url.to_string()),
    ]
}

/// The first pending card, once one is filed.
async fn first_card(agent: &Agent) -> PendingApproval {
    within("a card", async {
        loop {
            if let Some(card) = agent.approvals().pending().unwrap().into_iter().next() {
                return card;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
}

/// Runs `turn` (a submit or a resume) while answering the cards its call files, in order, one
/// per `answers`; calls `check` with each card's index and the card before answering it.
/// Returns what `turn` returned and the cards.
async fn answering<T>(
    agent: &Agent,
    turn: impl std::future::Future<Output = T>,
    answers: &[ApprovalAnswer],
    check: impl Fn(usize, &PendingApproval),
) -> (T, Vec<PendingApproval>) {
    tokio::join!(within("the turn", turn), async {
        let mut cards = Vec::new();
        for (i, answer) in answers.iter().enumerate() {
            let card = first_card(agent).await;
            check(i, &card);
            agent.approvals().answer(&card.id, *answer).await.unwrap();
            cards.push(card);
        }
        cards
    })
}

/// Answers the one pending card `answer` without resuming.
async fn answer_only(agent: &Agent, answer: ApprovalAnswer) -> PendingApproval {
    let card = the_card(agent);
    agent.approvals().answer(&card.id, answer).await.unwrap();
    card
}

/// Submits the turn and expects `Parked` while its fetch waits on the one card, a hop's, which
/// it returns (plan 2c Task 6: the call's task is blocked on the card).
async fn submit_parks_on_hop(agent: &Agent) -> PendingApproval {
    let outcome = within("submit", agent.submit("fetch it", "r1", None))
        .await
        .unwrap();
    assert_eq!(outcome, SubmitOutcome::Parked);
    let card = the_card(agent);
    assert_eq!(
        agent.approvals().waiting_tasks(),
        vec![card.task_id.clone()],
        "the fetch waits on the card"
    );
    card
}

/// The pages server: `/a` redirects to `/b`, which is a text page `b`.
async fn a_to_b() -> ScriptedServer {
    ScriptedServer::start(vec![
        (
            "/a",
            vec![vec![Step::Redirect(302, "/b".into()), Step::End]],
        ),
        ("/b", vec![page("text/plain", b"b".to_vec())]),
    ])
    .await
}

/// The owner's report: after "Allow this page" (once), a same-site redirect asks on a second
/// card of the same call (1a Ruling B3: the lease covers the exact URL), and answering it
/// fetches the hop. No Inbox notice.
#[tokio::test]
async fn page_once_redirect_asks_for_hop() {
    let dir = tempfile::tempdir().unwrap();
    let model = model(&[fetch_call(&format!("{PAGE}/a"))]).await;
    let pages = a_to_b().await;
    let agent = start(config(dir.path(), &model, &pages)).await;
    let outcome = within("submit", agent.submit("fetch it", "r1", None))
        .await
        .unwrap();
    assert_eq!(outcome, SubmitOutcome::Parked);
    let first = answer_only(&agent, ApprovalAnswer::Allow(GrantScope::Once)).await;
    // The resume returns once the hop waits on its card (plan 2c Task 7); the one after the
    // answer runs the call to its end.
    let (wake, cards) = answering(
        &agent,
        agent.resume(),
        &[ApprovalAnswer::Allow(GrantScope::Once)],
        |_, hop| {
            assert_eq!(hop.tool, "web_fetch");
            assert_eq!(
                hop.task_id, first.task_id,
                "the hop's card is the same call's"
            );
            assert_eq!(
                card_fields(&hop.request),
                page_fields(PAGE, &format!("{PAGE}/b"))
            );
            assert!(hop.site_allowed && !hop.local_network);
            let paths: Vec<String> = pages.requests().into_iter().map(|r| r.path).collect();
            assert_eq!(
                paths,
                vec!["/a"],
                "nothing fetched for the hop before its answer"
            );
        },
    )
    .await;
    wake.unwrap();
    within("resume", agent.resume()).await.unwrap();
    assert_eq!(cards.len(), 1);
    let results = tool_results(&agent).await;
    assert_eq!(
        results.last().unwrap(),
        "HTTP 200 http://page.test/b (text/plain)\nb"
    );
    assert!(agent.approvals().pending().unwrap().is_empty());
    let paths: Vec<String> = pages.requests().into_iter().map(|r| r.path).collect();
    assert_eq!(paths, vec!["/a", "/b"]);
    assert_eq!(capability_notices(&agent), 0);
    within("close", agent.close()).await.unwrap();
}

/// Review Focus 1: a granted page (or site) redirecting to another origin parks on a card for
/// `net:<other>`; the other origin gets nothing before the answer, and a deny is
/// `CapabilityDenied` with nothing sent there.
async fn other_origin_case(site: bool) {
    let dir = tempfile::tempdir().unwrap();
    let other = ScriptedServer::start(vec![("/x", vec![page("text/plain", b"no".to_vec())])]).await;
    let model = model(&[fetch_call(&format!("{PAGE}/a"))]).await;
    let pages = ScriptedServer::start(vec![(
        "/a",
        vec![vec![Step::Redirect(302, format!("{OTHER}/x")), Step::End]],
    )])
    .await;
    let mut cfg = config(dir.path(), &model, &pages);
    cfg.origin_rewrites.push((OTHER.into(), other.origin()));
    let agent = start(cfg).await;
    if !site {
        allow_always(&agent, PAGE);
    }
    let check = |_: usize, hop: &PendingApproval| {
        assert_eq!(
            card_fields(&hop.request),
            page_fields(OTHER, &format!("{OTHER}/x"))
        );
        assert!(other.requests().is_empty());
    };
    let deny = [ApprovalAnswer::Deny(GrantScope::Once)];
    if site {
        let outcome = within("submit", agent.submit("fetch it", "r1", None))
            .await
            .unwrap();
        assert_eq!(outcome, SubmitOutcome::Parked);
        answer_only(&agent, ApprovalAnswer::AllowSite(GrantScope::Always)).await;
        let (wake, _) = answering(&agent, agent.resume(), &deny, check).await;
        wake.unwrap();
        // The first resume returned while the hop waited on its card (plan 2c Task 7).
        within("resume", agent.resume()).await.unwrap();
    } else {
        let hop = submit_parks_on_hop(&agent).await;
        check(0, &hop);
        agent.approvals().answer(&hop.id, deny[0]).await.unwrap();
        within("resume", agent.resume()).await.unwrap();
    }
    let results = tool_results(&agent).await;
    let last = results.last().unwrap();
    // Egress asks the hop's card itself: its deny reads as the first card's, naming the request.
    assert!(
        last.starts_with(&format!(
            "CapabilityDenied: Denied by the user: net:{OTHER} GET {OTHER}/x"
        )),
        "{last}"
    );
    assert!(other.requests().is_empty());
    assert_eq!(pages.requests().len(), 1);
    assert_eq!(capability_notices(&agent), 0);
    within("close", agent.close()).await.unwrap();
}

#[tokio::test]
async fn other_origin_redirect_asks_for_hop() {
    other_origin_case(false).await;
    other_origin_case(true).await;
}

/// Review Focus 2: with the site granted, `/a` and `/b` redirecting to each other stop after
/// 10 redirects (11 requests), with no card.
#[tokio::test]
async fn redirect_loop_stops_at_limit() {
    let dir = tempfile::tempdir().unwrap();
    let model = model(&[fetch_call(&format!("{PAGE}/a"))]).await;
    let to = |path: &str| vec![Step::Redirect(302, path.into()), Step::End];
    let pages = ScriptedServer::start(vec![
        ("/a", (0..6).map(|_| to("/b")).collect()),
        ("/b", (0..6).map(|_| to("/a")).collect()),
    ])
    .await;
    let agent = start(config(dir.path(), &model, &pages)).await;
    allow_always(&agent, PAGE);
    let results = answered(&agent, 1, Duration::from_secs(30)).await;
    assert!(
        results[0].starts_with("Network: more than 10 redirects"),
        "{}",
        results[0]
    );
    assert_eq!(pages.requests().len(), 11);
    assert_eq!(capability_notices(&agent), 0);
    within("close", agent.close()).await.unwrap();
}

/// Owner answer 1: a hop to a private address (here the loopback literal of a local server)
/// asks on a local-network card that offers no site and no duration; Rust refuses those
/// answers. Deny is `CapabilityDenied` with no request made; Once fetches the pinned address.
async fn local_case(allow: bool) {
    let dir = tempfile::tempdir().unwrap();
    let local =
        ScriptedServer::start(vec![("/x", vec![page("text/plain", b"local".to_vec())])]).await;
    let target = format!("{}/x", local.origin());
    let model = model(&[fetch_call(&format!("{PAGE}/a"))]).await;
    let pages = ScriptedServer::start(vec![(
        "/a",
        vec![vec![Step::Redirect(302, target.clone()), Step::End]],
    )])
    .await;
    let agent = start(config(dir.path(), &model, &pages)).await;
    allow_always(&agent, PAGE);
    // Neither a site grant for the local origin covers the hop.
    allow_always(&agent, &local.origin());
    let answer = if allow {
        ApprovalAnswer::Allow(GrantScope::Once)
    } else {
        ApprovalAnswer::Deny(GrantScope::Once)
    };
    let card = submit_parks_on_hop(&agent).await;
    assert!(
        card.local_network && !card.site_allowed && card.once_allowed,
        "{card:?}"
    );
    assert!(
        card.description
            .starts_with("This redirect goes to a device on your local network (127.0.0.1)."),
        "{}",
        card.description
    );
    assert_eq!(
        card_fields(&card.request),
        page_fields(&local.origin(), &target)
    );
    for answer in [
        ApprovalAnswer::AllowSite(GrantScope::Once),
        ApprovalAnswer::Allow(GrantScope::OneHour),
    ] {
        assert!(agent.approvals().answer(&card.id, answer).await.is_err());
    }
    assert!(local.requests().is_empty());
    agent.approvals().answer(&card.id, answer).await.unwrap();
    within("resume", agent.resume()).await.unwrap();
    let results = tool_results(&agent).await;
    let last = results.last().unwrap();
    if allow {
        assert_eq!(last, &format!("HTTP 200 {target} (text/plain)\nlocal"));
        assert_eq!(local.requests().len(), 1);
    } else {
        assert!(
            last.starts_with(&format!(
                "CapabilityDenied: Denied by the user: net:{} GET {target}",
                local.origin()
            )),
            "{last}"
        );
        assert!(local.requests().is_empty());
    }
    assert!(agent.approvals().pending().unwrap().is_empty());
    assert_eq!(capability_notices(&agent), 0);
    within("close", agent.close()).await.unwrap();
}

#[tokio::test]
async fn redirect_to_private_literal_asks_local_card() {
    local_case(false).await;
    local_case(true).await;
}

/// The broker of the stopped agent in `dir`, as the trusted channel opens it offline.
fn offline_broker(dir: &Path) -> Arc<Broker> {
    let store = PolicyStore::open(&dir.join("policy/policy.db")).unwrap();
    let defaults = Defaults {
        model_providers: vec!["anthropic".into()],
        ..Defaults::default()
    };
    Broker::new(store, defaults, Arc::new(SystemClock))
}

/// Answers a page call's card `Allow(Once)` and resumes it until its fetch waits on its redirect
/// hop's card, which it returns (the resume returns then, waiting on the user: plan 2c Task 7);
/// then runs `then` while the fetch waits, resumes again until the turn ends, and returns what
/// `then` returned.
async fn waiting_on_hop<T>(
    agent: &Agent,
    then: impl std::future::Future<Output = T>,
) -> (PendingApproval, T) {
    let outcome = within("submit", agent.submit("fetch it", "r1", None))
        .await
        .unwrap();
    assert_eq!(outcome, SubmitOutcome::Parked);
    answer_only(agent, ApprovalAnswer::Allow(GrantScope::Once)).await;
    let wake = within("resume", agent.resume()).await.unwrap();
    assert!(wake.waiting_on_user && !wake.active, "{wake:?}");
    let hop = first_card(agent).await;
    assert_eq!(
        card_fields(&hop.request),
        page_fields(PAGE, &format!("{PAGE}/b"))
    );
    let out = then.await;
    within("resume", agent.resume()).await.unwrap();
    (hop, out)
}

/// Review Focus 5 and Task 4 R3: aborting the turn while its fetch waits on a hop's card
/// cancels the card: nothing is delivered and no notice is left.
#[tokio::test]
async fn hop_card_cancelled_by_abort() {
    let dir = tempfile::tempdir().unwrap();
    let model = model(&[fetch_call(&format!("{PAGE}/a"))]).await;
    let pages = a_to_b().await;
    let agent = start(config(dir.path(), &model, &pages)).await;
    waiting_on_hop(&agent, async {
        agent.debug_call("agent", "debugAbort", "[]").await.unwrap();
    })
    .await;
    assert!(agent.approvals().pending().unwrap().is_empty());
    assert!(offline_broker(dir.path()).undelivered().unwrap().is_empty());
    let paths: Vec<String> = pages.requests().into_iter().map(|r| r.path).collect();
    assert_eq!(paths, vec!["/a"]);
    assert_eq!(capability_notices(&agent), 0);
    within("close", agent.close()).await.unwrap();
}

/// Review Focus 5: a hop's card answered while PiDroid is stopped is used at the next boot: the
/// replay-safe call reruns from the start, and its rerun's identical hop proceeds on that
/// answer with no second card.
#[tokio::test]
async fn hop_answer_while_stopped_delivered_on_boot() {
    let dir = tempfile::tempdir().unwrap();
    let model = model(&[fetch_call(&format!("{PAGE}/a"))]).await;
    // `/a` is fetched again by the rerun.
    let pages = ScriptedServer::start(vec![
        (
            "/a",
            (0..2)
                .map(|_| vec![Step::Redirect(302, "/b".into()), Step::End])
                .collect(),
        ),
        ("/b", vec![page("text/plain", b"b".to_vec())]),
    ])
    .await;
    let cfg = || config(dir.path(), &model, &pages);
    let agent = start(cfg()).await;
    let outcome = within("submit", agent.submit("fetch it", "r1", None))
        .await
        .unwrap();
    assert_eq!(outcome, SubmitOutcome::Parked);
    answer_only(&agent, ApprovalAnswer::Allow(GrantScope::Once)).await;
    // The resume returns once the fetch waits on its hop's card (plan 2c Task 7).
    let wake = within("resume", agent.resume()).await.unwrap();
    assert!(wake.waiting_on_user && !wake.active, "{wake:?}");
    let hop = first_card(&agent).await;
    assert_eq!(
        card_fields(&hop.request),
        page_fields(PAGE, &format!("{PAGE}/b"))
    );
    within("close", agent.close()).await.unwrap();
    {
        let channel = ApprovalChannel::offline(offline_broker(dir.path()));
        let pending = channel.pending().unwrap();
        assert_eq!(pending.len(), 1, "{pending:?}");
        channel
            .answer(&pending[0].id, ApprovalAnswer::Allow(GrantScope::Once))
            .await
            .unwrap();
    }
    let agent = start(cfg()).await;
    let wake = within("resume", agent.resume()).await.unwrap();
    assert!(!wake.active, "{wake:?}");
    let results = tool_results(&agent).await;
    assert_eq!(
        results.last().unwrap(),
        "HTTP 200 http://page.test/b (text/plain)\nb"
    );
    let paths: Vec<String> = pages.requests().into_iter().map(|r| r.path).collect();
    assert_eq!(paths, vec!["/a", "/a", "/b"]);
    assert!(offline_broker(dir.path()).undelivered().unwrap().is_empty());
    assert_eq!(capability_notices(&agent), 0);
    within("close", agent.close()).await.unwrap();
}

/// Stops while a call's fetch waits on the local-network card of its hop from `PAGE/a` to
/// `target` (the pages server must serve `/a` twice), answers the card `answer` while stopped,
/// and restarts with `cfg`; returns the restarted agent once the call's rerun has finished.
async fn local_answer_after_restart(
    dir: &Path,
    cfg: impl Fn() -> AgentConfig,
    target: &str,
    grant_local: Option<&str>,
    answer: ApprovalAnswer,
) -> Agent {
    let agent = start(cfg()).await;
    allow_always(&agent, PAGE);
    if let Some(origin) = grant_local {
        allow_always(&agent, origin);
    }
    let card = submit_parks_on_hop(&agent).await;
    assert!(card.local_network, "{card:?}");
    let url = card_fields(&card.request).pop().unwrap().1;
    assert_eq!(url, target);
    within("close", agent.close()).await.unwrap();
    {
        let channel = ApprovalChannel::offline(offline_broker(dir));
        channel.answer(&card.id, answer).await.unwrap();
    }
    let agent = start(cfg()).await;
    let wake = within("resume", agent.resume()).await.unwrap();
    assert!(!wake.active, "{wake:?}");
    assert!(agent.approvals().pending().unwrap().is_empty());
    agent
}

/// Review fix 1: a local-network hop stays local across a restart. With a site grant for the
/// private origin already there, a Deny answered while stopped is still `CapabilityDenied`,
/// and nothing is sent to the device.
#[tokio::test]
async fn local_deny_after_restart_beats_site_grant() {
    let dir = tempfile::tempdir().unwrap();
    let local =
        ScriptedServer::start(vec![("/x", vec![page("text/plain", b"local".to_vec())])]).await;
    let target = format!("{}/x", local.origin());
    let model = model(&[fetch_call(&format!("{PAGE}/a"))]).await;
    let pages = ScriptedServer::start(vec![(
        "/a",
        (0..2)
            .map(|_| vec![Step::Redirect(302, target.clone()), Step::End])
            .collect(),
    )])
    .await;
    let cfg = || config(dir.path(), &model, &pages);
    let agent = local_answer_after_restart(
        dir.path(),
        cfg,
        &target,
        Some(&local.origin()),
        ApprovalAnswer::Deny(GrantScope::Once),
    )
    .await;
    let results = tool_results(&agent).await;
    let last = results.last().unwrap();
    assert!(
        last.starts_with(&format!(
            "CapabilityDenied: Denied by the user: net:{} GET {target}",
            local.origin()
        )),
        "{last}"
    );
    assert!(local.requests().is_empty());
    assert_eq!(capability_notices(&agent), 0);
    within("close", agent.close()).await.unwrap();
}

/// Review fix 1 and Minor 2: a hop to a hostname that resolved to a private address, allowed
/// while stopped, connects after the restart to the address stored with its card (the SSRF
/// resolver, which would refuse the name, is not asked).
#[tokio::test]
async fn local_hostname_allow_after_restart_uses_pin() {
    let dir = tempfile::tempdir().unwrap();
    let local =
        ScriptedServer::start(vec![("/x", vec![page("text/plain", b"nas".to_vec())])]).await;
    let port = local.origin().rsplit(':').next().unwrap().to_string();
    let target = format!("http://nas.test:{port}/x");
    let model = model(&[fetch_call(&format!("{PAGE}/a"))]).await;
    let pages = ScriptedServer::start(vec![(
        "/a",
        (0..2)
            .map(|_| vec![Step::Redirect(302, target.clone()), Step::End])
            .collect(),
    )])
    .await;
    let cfg = || {
        let mut cfg = config(dir.path(), &model, &pages);
        cfg.debug_dns_overrides = vec![("nas.test".into(), "127.0.0.1".parse().unwrap())];
        cfg
    };
    let agent = local_answer_after_restart(
        dir.path(),
        cfg,
        &target,
        None,
        ApprovalAnswer::Allow(GrantScope::Once),
    )
    .await;
    let results = tool_results(&agent).await;
    assert_eq!(
        results.last().unwrap(),
        &format!("HTTP 200 {target} (text/plain)\nnas")
    );
    assert_eq!(local.requests().len(), 1);
    within("close", agent.close()).await.unwrap();
}

/// Fix round 2 (owner ruling): a redirect inside a private origin the user already granted
/// (same origin as the URL that returned it) is not a local-network hop: the grant covers it,
/// with no card.
#[tokio::test]
async fn same_origin_redirect_inside_private_origin_no_card() {
    let dir = tempfile::tempdir().unwrap();
    let local = ScriptedServer::start(vec![
        (
            "/a",
            vec![vec![Step::Redirect(302, "/b".into()), Step::End]],
        ),
        ("/b", vec![page("text/plain", b"b".to_vec())]),
    ])
    .await;
    let model = model(&[fetch_call(&format!("{}/a", local.origin()))]).await;
    let pages = ScriptedServer::start(vec![]).await;
    let agent = start(config(dir.path(), &model, &pages)).await;
    allow_always(&agent, &local.origin());
    let results = answered(&agent, 1, Duration::from_secs(30)).await;
    assert_eq!(
        results[0],
        format!("HTTP 200 {}/b (text/plain)\nb", local.origin())
    );
    let paths: Vec<String> = local.requests().into_iter().map(|r| r.path).collect();
    assert_eq!(paths, vec!["/a", "/b"]);
    assert_eq!(capability_notices(&agent), 0);
    within("close", agent.close()).await.unwrap();
}

/// Fix round 2: a public page redirecting into a private hostname asks on the local-network
/// card even though that origin is granted. After `Allow(Once)`, a redirect inside the device
/// (same origin) follows the normal rules (the grant covers it, no card) and connects to the
/// address pinned for the earlier hop: the SSRF resolver, which would refuse the name, is not
/// asked.
#[tokio::test]
async fn local_hop_then_same_origin_redirect_keeps_pin() {
    let dir = tempfile::tempdir().unwrap();
    let local = ScriptedServer::start(vec![
        (
            "/x",
            vec![vec![Step::Redirect(302, "/y".into()), Step::End]],
        ),
        ("/y", vec![page("text/plain", b"nas".to_vec())]),
    ])
    .await;
    let port = local.origin().rsplit(':').next().unwrap().to_string();
    let nas = format!("http://nas.test:{port}");
    let model = model(&[fetch_call(&format!("{PAGE}/a"))]).await;
    let pages = ScriptedServer::start(vec![(
        "/a",
        vec![vec![Step::Redirect(302, format!("{nas}/x")), Step::End]],
    )])
    .await;
    let mut cfg = config(dir.path(), &model, &pages);
    cfg.debug_dns_overrides = vec![("nas.test".into(), "127.0.0.1".parse().unwrap())];
    let agent = start(cfg).await;
    allow_always(&agent, PAGE);
    allow_always(&agent, &nas);
    let card = submit_parks_on_hop(&agent).await;
    assert!(card.local_network && !card.site_allowed, "{card:?}");
    assert_eq!(
        card_fields(&card.request),
        page_fields(&nas, &format!("{nas}/x"))
    );
    agent
        .approvals()
        .answer(&card.id, ApprovalAnswer::Allow(GrantScope::Once))
        .await
        .unwrap();
    within("resume", agent.resume()).await.unwrap();
    assert!(agent.approvals().pending().unwrap().is_empty());
    let results = tool_results(&agent).await;
    assert_eq!(
        results.last().unwrap(),
        &format!("HTTP 200 {nas}/y (text/plain)\nnas")
    );
    let paths: Vec<String> = local.requests().into_iter().map(|r| r.path).collect();
    assert_eq!(paths, vec!["/x", "/y"]);
    assert_eq!(capability_notices(&agent), 0);
    within("close", agent.close()).await.unwrap();
}

// ---- "Site and subdomains" (app-test fix-ups Task 5) ----

const DDG: &str = "https://duckduckgo.com";
const DDG_HTML: &str = "https://html.duckduckgo.com";
const DDG_NET: &str = "https://duckduckgo.net";

/// The owner's case: an agent whose model calls `web_fetch https://duckduckgo.com/?q=heron`,
/// with `duckduckgo.com`, `html.duckduckgo.com` and `duckduckgo.net` each rewritten to its own
/// server. `duckduckgo.com`'s `/` redirects to `html.duckduckgo.com/?q=heron`, or with `to_net`
/// to `duckduckgo.net/`.
struct DdgCase {
    agent: Agent,
    _model: ScriptedServer,
    ddg: ScriptedServer,
    html: ScriptedServer,
    other: ScriptedServer,
}

async fn ddg_case(dir: &Path, to_net: bool) -> DdgCase {
    let model = model(&[fetch_call(&format!("{DDG}/?q=heron"))]).await;
    let to = if to_net {
        format!("{DDG_NET}/")
    } else {
        format!("{DDG_HTML}/?q=heron")
    };
    let ddg =
        ScriptedServer::start(vec![("/", vec![vec![Step::Redirect(302, to), Step::End]])]).await;
    let html =
        ScriptedServer::start(vec![("/", vec![page("text/plain", b"heron".to_vec())])]).await;
    let other = ScriptedServer::start(vec![("/", vec![page("text/plain", b"net".to_vec())])]).await;
    let mut cfg = test_config(dir, &model.origin());
    cfg.origin_rewrites.push((DDG.into(), ddg.origin()));
    cfg.origin_rewrites.push((DDG_HTML.into(), html.origin()));
    cfg.origin_rewrites.push((DDG_NET.into(), other.origin()));
    DdgCase {
        agent: start(cfg).await,
        _model: model,
        ddg,
        html,
        other,
    }
}

/// The owner's report: after "site and subdomains" on the one card, `duckduckgo.com`'s
/// redirect to `html.duckduckgo.com` is followed with no second card.
#[tokio::test]
async fn subdomain_grant_covers_duckduckgo_redirect() {
    let dir = tempfile::tempdir().unwrap();
    let DdgCase {
        agent,
        _model,
        ddg,
        html,
        ..
    } = ddg_case(dir.path(), false).await;
    let outcome = within("submit", agent.submit("search", "r1", None))
        .await
        .unwrap();
    assert_eq!(outcome, SubmitOutcome::Parked);
    let card = the_card(&agent);
    assert_eq!(
        card_fields(&card.request),
        page_fields(DDG, &format!("{DDG}/?q=heron"))
    );
    assert_eq!(card.domain.as_deref(), Some("duckduckgo.com"));
    answer_only(&agent, ApprovalAnswer::AllowSubdomains(GrantScope::Once)).await;
    within("resume", agent.resume()).await.unwrap();
    assert!(
        agent.approvals().pending().unwrap().is_empty(),
        "one card only"
    );
    // Each answered allow mints one grant: one card was filed.
    let grants = agent.grants().list().unwrap();
    assert_eq!(grants.len(), 1, "{grants:?}");
    assert_eq!(grants[0].target, Target::Subdomains);
    let results = tool_results(&agent).await;
    assert_eq!(
        results.last().unwrap(),
        "HTTP 200 https://html.duckduckgo.com/?q=heron (text/plain)\nheron"
    );
    assert_eq!((ddg.requests().len(), html.requests().len()), (1, 1));
    assert!(agent.notices().unwrap().is_empty());
    within("close", agent.close()).await.unwrap();
    assert_eq!(approvals_filed(dir.path()), 1, "exactly one card was filed");
}

/// How many approval cards the stopped agent in `dir` filed, answered or not.
fn approvals_filed(dir: &Path) -> i64 {
    rusqlite::Connection::open(dir.join("policy/policy.db"))
        .unwrap()
        .query_row("SELECT COUNT(*) FROM approvals", [], |r| r.get(0))
        .unwrap()
}

/// Task 5 fix round 1: a "site and subdomains" grant never applies to a hop pinned to a LAN
/// device. `www.example.com` (granted by the subdomain grant on `example.com`) redirects to
/// `lan.example.com`, which resolves to a loopback address: its local-network card is allowed
/// once. The device then redirects inside its own origin (pinned, not `local_network`): the
/// subdomain grant, which the fetch was authorized with, must not cover that hop, so it asks
/// on a card of its own; nothing reaches `/y` before that answer.
#[tokio::test]
async fn subdomain_grant_does_not_cover_pinned_hop() {
    let dir = tempfile::tempdir().unwrap();
    let local = ScriptedServer::start(vec![
        (
            "/x",
            vec![vec![Step::Redirect(307, "/y".into()), Step::End]],
        ),
        ("/y", vec![page("text/plain", b"nas".to_vec())]),
    ])
    .await;
    let port = local.origin().rsplit(':').next().unwrap().to_string();
    let www = format!("http://www.example.com:{port}");
    let lan = format!("http://lan.example.com:{port}");
    let model = model(&[fetch_call(&format!("{www}/a"))]).await;
    let pages = ScriptedServer::start(vec![(
        "/a",
        vec![vec![Step::Redirect(302, format!("{lan}/x")), Step::End]],
    )])
    .await;
    let mut cfg = test_config(dir.path(), &model.origin());
    cfg.origin_rewrites.push((www.clone(), pages.origin()));
    cfg.debug_dns_overrides = vec![("lan.example.com".into(), "127.0.0.1".parse().unwrap())];
    let agent = start(cfg).await;
    agent
        .grants()
        .set(GrantSpec {
            capability: net(&format!("http://example.com:{port}")),
            target: Target::Subdomains,
            mode: Mode::Allow,
            scope: GrantScope::OneHour,
        })
        .unwrap();
    let card = submit_parks_on_hop(&agent).await;
    assert!(card.local_network && card.domain.is_none(), "{card:?}");
    assert_eq!(
        card_fields(&card.request),
        page_fields(&lan, &format!("{lan}/x"))
    );
    agent
        .approvals()
        .answer(&card.id, ApprovalAnswer::Allow(GrantScope::Once))
        .await
        .unwrap();
    let (wake, cards) = answering(
        &agent,
        agent.resume(),
        &[ApprovalAnswer::Allow(GrantScope::Once)],
        |_, hop| {
            assert!(!hop.local_network && hop.domain.is_none(), "{hop:?}");
            assert_eq!(
                card_fields(&hop.request),
                page_fields(&lan, &format!("{lan}/y"))
            );
            let paths: Vec<String> = local.requests().into_iter().map(|r| r.path).collect();
            assert_eq!(paths, vec!["/x"], "nothing sent to /y before its answer");
        },
    )
    .await;
    wake.unwrap();
    within("resume", agent.resume()).await.unwrap();
    assert_eq!(cards.len(), 1);
    let results = tool_results(&agent).await;
    assert_eq!(
        results.last().unwrap(),
        &format!("HTTP 200 {lan}/y (text/plain)\nnas")
    );
    within("close", agent.close()).await.unwrap();
    assert_eq!(approvals_filed(dir.path()), 2);
}

/// "Allow this site" stays on its origin: the redirect to the subdomain asks on a second card,
/// for `net:https://html.duckduckgo.com`, before anything is sent there.
#[tokio::test]
async fn site_grant_still_asks_for_subdomain_redirect() {
    let dir = tempfile::tempdir().unwrap();
    let DdgCase {
        agent,
        _model,
        ddg,
        html,
        ..
    } = ddg_case(dir.path(), false).await;
    let outcome = within("submit", agent.submit("search", "r1", None))
        .await
        .unwrap();
    assert_eq!(outcome, SubmitOutcome::Parked);
    answer_only(&agent, ApprovalAnswer::AllowSite(GrantScope::Once)).await;
    let (wake, cards) = answering(
        &agent,
        agent.resume(),
        &[ApprovalAnswer::Allow(GrantScope::Once)],
        |_, hop| {
            assert_eq!(
                hop.request.capability().to_string(),
                format!("net:{DDG_HTML}")
            );
            assert_eq!(
                card_fields(&hop.request),
                page_fields(DDG_HTML, &format!("{DDG_HTML}/?q=heron"))
            );
            assert!(html.requests().is_empty(), "nothing sent before the answer");
        },
    )
    .await;
    wake.unwrap();
    within("resume", agent.resume()).await.unwrap();
    assert_eq!(cards.len(), 1);
    let results = tool_results(&agent).await;
    assert_eq!(
        results.last().unwrap(),
        "HTTP 200 https://html.duckduckgo.com/?q=heron (text/plain)\nheron"
    );
    assert_eq!((ddg.requests().len(), html.requests().len()), (1, 1));
    within("close", agent.close()).await.unwrap();
}

/// A subdomain grant stops at its registrable domain: a redirect to `duckduckgo.net` parks on
/// its own card, and nothing is sent there before the answer (here a deny).
#[tokio::test]
async fn subdomain_redirect_other_domain_asks() {
    let dir = tempfile::tempdir().unwrap();
    let DdgCase {
        agent,
        _model,
        ddg,
        other,
        ..
    } = ddg_case(dir.path(), true).await;
    let outcome = within("submit", agent.submit("search", "r1", None))
        .await
        .unwrap();
    assert_eq!(outcome, SubmitOutcome::Parked);
    answer_only(&agent, ApprovalAnswer::AllowSubdomains(GrantScope::Once)).await;
    let (wake, _) = answering(
        &agent,
        agent.resume(),
        &[ApprovalAnswer::Deny(GrantScope::Once)],
        |_, hop| {
            assert_eq!(
                card_fields(&hop.request),
                page_fields(DDG_NET, &format!("{DDG_NET}/"))
            );
            assert!(
                other.requests().is_empty(),
                "nothing sent before the answer"
            );
        },
    )
    .await;
    wake.unwrap();
    within("resume", agent.resume()).await.unwrap();
    let results = tool_results(&agent).await;
    let last = results.last().unwrap();
    assert!(
        last.starts_with(&format!(
            "CapabilityDenied: Denied by the user: net:{DDG_NET} GET {DDG_NET}/"
        )),
        "{last}"
    );
    assert!(other.requests().is_empty());
    assert_eq!(ddg.requests().len(), 1);
    within("close", agent.close()).await.unwrap();
}
