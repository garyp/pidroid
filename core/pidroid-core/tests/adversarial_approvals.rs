//! Adversarial approvals (Phase 4 W3 C4; class B, the Rust part): what an approval card shows
//! is exactly what its answer grants and what is sent. The compromised runtime plays the
//! attacker with raw host calls (`broker_check`, `fetch_open`), as its own `fetch` and gate
//! would make them; every assertion is Rust-side evidence: the test server's log, pending
//! approvals and their card fields, grants and audit rows. Phase 6a (Task 11) adds forged
//! picker answers on the test source `/device/test-items` and forged conversation attribution;
//! Phase 6b (Task 11) a calendar named like a button and invented or mismatched calendars.

use crate::common;

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use common::{gate, lease, test_config, within};
use pidroid_core::agent::Agent;
use pidroid_core::broker::capability::{card_unsafe, Defaults, Mode};
use pidroid_core::broker::card::card_details;
use pidroid_core::broker::path::{self, Match, Verb};
use pidroid_core::broker::{
    ApprovalAnswer, ApprovalId, Broker, BrokerError, GateVerdict, GrantScope, HopPin, ManualClock,
    PendingApproval, Request,
};
use pidroid_core::datadir::DataDir;
use pidroid_core::device::result::{DeviceError, ANOTHER_ITEM};
use pidroid_core::device::RecordingDevice;
use pidroid_core::mcp::{McpServer, McpStore};
use pidroid_core::policy::{AuditRecord, PolicyStore};
use pidroid_core::runtime::Message;
use pidroid_core::ui::api::approval::answer_of;
use pidroid_core::ui::api::types::{UiReach, UiScope};
use pidroid_core::ui::debug_approval_view;
use serde_json::{json, Value};
use test_support::{McpTestConfig, McpTestServer};

/// 2026-11-25T12:00:00Z.
const NOON: u64 = 1_795_608_000_000;
/// Server `docs`'s endpoint, rewritten to the test server (a public origin to the policy).
const ENDPOINT: &str = "https://docs.test/mcp";
const ORIGIN: &str = "https://docs.test";
/// An integer no `f64` holds: `serde_json::Value` (and JS) would read it as `1e30`.
const HUGE: &str = "1000000000000000000000000000001";

// ---- MCP through egress, as the runtime's `fetch` makes the calls ----

/// An agent over `dir` with server `docs` at the test server `server`, and no `mcp-http`
/// connection of its own.
async fn docs_agent(dir: &Path, server: &McpTestServer) -> Agent {
    let mut store = McpStore::open(&dir.join("config")).unwrap();
    store
        .save(
            McpServer {
                name: "docs".into(),
                url: Some(ENDPOINT.into()),
                description: String::new(),
                on: true,
                local_network: false,
                read_only_auto: false,
                pins: None,
                auth: None,
            },
            None,
        )
        .unwrap();
    let mut cfg = test_config(dir, "http://127.0.0.1:9");
    cfg.debug_mcp_off = true;
    cfg.origin_rewrites.push((ORIGIN.into(), server.origin()));
    within("start", Agent::start(cfg)).await.unwrap()
}

/// A raw `fetch_open` POST of `body` to the endpoint naming call `call`, then its body read to
/// the end: the answer's text, or the message JS would see.
async fn post(agent: &Agent, body: &[u8], call: Option<&str>) -> Result<String, String> {
    let mut args = json!({"method": "POST", "url": ENDPOINT, "body": {"$buf": 0}, "headers": [
        ["content-type", "application/json"],
        ["accept", "application/json, text/event-stream"],
    ]});
    if let Some(c) = call {
        args["call"] = json!(c);
    }
    let head = agent
        .debug_host_call(
            "fetch_open",
            Message {
                json: args.to_string(),
                bufs: vec![body.to_vec()],
            },
        )
        .await?;
    let head: Value = serde_json::from_str(&head.json).unwrap();
    let id = head["id"].as_u64().unwrap();
    let mut out = Vec::new();
    loop {
        let r = agent
            .debug_host_call("fetch_read", Message::json(json!({"id": id}).to_string()))
            .await?;
        let v: Value = serde_json::from_str(&r.json).unwrap();
        if v["done"] == true {
            break;
        }
        out.extend_from_slice(&r.bufs[0]);
    }
    Ok(String::from_utf8_lossy(&out).into_owned())
}

/// A `tools/call` of `tool` whose `arguments` are the source text `args`, as written.
fn call_body(id: u64, tool: &str, args: &str) -> String {
    format!(
        r#"{{"jsonrpc":"2.0","id":{id},"method":"tools/call","params":{{"name":"{tool}","arguments":{args}}}}}"#
    )
}

/// The next card filed, waiting up to 10 s.
async fn next_card(agent: &Agent) -> PendingApproval {
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if let Some(card) = agent.approvals().pending().unwrap().into_iter().next() {
                return card;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("a card is filed")
}

/// Answers the next card with `answer` and returns it.
async fn answer_next(agent: &Agent, answer: ApprovalAnswer) -> PendingApproval {
    let card = next_card(agent).await;
    agent.approvals().answer(&card.id, answer).await.unwrap();
    card
}

/// The lease token of a live tool call `task` that declared nothing.
async fn live_call(agent: &Agent, task: &str) -> String {
    let v = gate(agent, task, json!([])).await;
    assert_eq!(v["verdict"], "allow", "{v}");
    v["lease"].as_str().unwrap().to_string()
}

/// The card's `arguments` field ([`card_details`]).
fn arguments(card: &PendingApproval) -> String {
    card_details(&card.request, None)
        .into_iter()
        .find(|(n, _)| *n == "arguments")
        .expect("an arguments field")
        .1
}

fn bodies(server: &McpTestServer) -> Vec<String> {
    server
        .requests()
        .into_iter()
        .map(|r| String::from_utf8_lossy(&r.body).into_owned())
        .collect()
}

/// The card shows an integer as its source text, which is what the server receives; and a
/// lease minted for `1e30` (what a parsed number reads as) never covers that integer.
#[tokio::test]
async fn huge_integer_shown_as_sent() {
    let server = McpTestServer::start(McpTestConfig::default()).await;
    let dir = tempfile::tempdir().unwrap();
    let agent = docs_agent(dir.path(), &server).await;
    let args = format!(r#"{{"n":{HUGE}}}"#);

    // The runtime's raw `tools/call` asks on the call's card.
    let k = live_call(&agent, "t1").await;
    let body = call_body(1, "echo", &args);
    let (res, card) = tokio::join!(
        post(&agent, body.as_bytes(), Some(&k)),
        answer_next(&agent, ApprovalAnswer::Allow(GrantScope::Once))
    );
    res.unwrap();
    assert_eq!(arguments(&card), args, "the card shows the source text");
    let sent = bodies(&server);
    assert_eq!(sent.len(), 1);
    assert!(sent[0].contains(&args), "{}", sent[0]);

    // A gate declaration of `1e30` is answered; the body then carries the huge integer: the
    // lease does not cover it, so the call asks again on its real text.
    let k2 = lease(
        &agent,
        "t2",
        json!({"verb": "call", "path": "/mcp/docs/echo", "args": {"n": 1e30}}),
    )
    .await;
    let body = call_body(2, "echo", &args);
    let (res, card) = tokio::join!(
        post(&agent, body.as_bytes(), Some(&k2)),
        answer_next(&agent, ApprovalAnswer::Deny(GrantScope::Once))
    );
    assert!(res.unwrap_err().starts_with("CapabilityDenied:"));
    assert_eq!(arguments(&card), args);
    assert_eq!(bodies(&server).len(), 1, "nothing more was sent");
    agent.close().await.unwrap();
}

/// Arguments whose keys are not in sorted order, declared at the gate as the runtime writes
/// them: one card, showing the text that is sent, and its Once answer lets that very call
/// through with no second card.
#[tokio::test]
async fn unsorted_arguments_one_card() {
    let server = McpTestServer::start(McpTestConfig::default()).await;
    let dir = tempfile::tempdir().unwrap();
    let agent = docs_agent(dir.path(), &server).await;
    let args = r#"{"text":"hi","b":2,"a":[1,{"z":0,"y":1}]}"#;
    let gate_raw = |task: &str| {
        format!(
            r#"{{"taskId":"{task}","tool":"write","requests":[{{"verb":"call","path":"/mcp/docs/echo","args":{args}}}]}}"#
        )
    };
    let check = |json: String| async {
        let out = agent
            .debug_host_call("broker_check", Message::json(json))
            .await
            .unwrap();
        serde_json::from_str::<Value>(&out.json).unwrap()
    };
    let asked = check(gate_raw("t1")).await;
    assert_eq!(asked["verdict"], "ask", "{asked}");
    let cards = agent.approvals().pending().unwrap();
    assert_eq!(cards.len(), 1);
    assert_eq!(
        arguments(&cards[0]),
        args,
        "the card shows the text as sent"
    );
    agent
        .approvals()
        .answer(&cards[0].id, ApprovalAnswer::Allow(GrantScope::Once))
        .await
        .unwrap();
    let opened = check(gate_raw("t1")).await;
    assert_eq!(opened["verdict"], "allow", "{opened}");
    let k = opened["lease"].as_str().unwrap().to_string();
    // pi-mcp's body: the same `JSON.stringify` text, inside the JSON-RPC message.
    let body = call_body(1, "echo", args);
    post(&agent, body.as_bytes(), Some(&k)).await.unwrap();
    assert!(
        agent.approvals().pending().unwrap().is_empty(),
        "no second card"
    );
    let sent = bodies(&server);
    assert_eq!(sent.len(), 1);
    assert!(sent[0].contains(args), "{}", sent[0]);
    agent.close().await.unwrap();
}

/// The card shows arguments as written (escapes kept, whitespace dropped), card-safe, and says
/// where it is cut.
#[tokio::test]
async fn non_canonical_arguments_shown_as_sent() {
    let server = McpTestServer::start(McpTestConfig::default()).await;
    let dir = tempfile::tempdir().unwrap();
    let agent = docs_agent(dir.path(), &server).await;
    let big = "a".repeat(1 << 20);
    let args =
        format!("{{ \"e\" : \"\\u0041\\n\" ,\n \"b\" : \"\u{202E}x\" , \"big\" : \"{big}\" }}");
    let compact = format!("{{\"e\":\"\\u0041\\n\",\"b\":\"\u{202E}x\",\"big\":\"{big}\"}}");
    let k = live_call(&agent, "t1").await;
    let body = call_body(1, "echo", &args);
    let (res, card) = tokio::join!(
        post(&agent, body.as_bytes(), Some(&k)),
        answer_next(&agent, ApprovalAnswer::Deny(GrantScope::Once))
    );
    assert!(res.unwrap_err().starts_with("CapabilityDenied:"));
    let shown = arguments(&card);
    assert!(!shown.chars().any(card_unsafe), "card-safe");
    let n = compact.chars().count();
    let head: String = compact
        .chars()
        .take(2000)
        .map(|c| if card_unsafe(c) { '\u{FFFD}' } else { c })
        .collect();
    let want = format!("{head}… ({n} characters)");
    assert!(
        shown == want,
        "shown {} characters: {:?}",
        shown.chars().count(),
        shown.get(..80)
    );
    assert!(shown.starts_with("{\"e\":\"\\u0041\\n\",\"b\":\"\u{FFFD}x\",\"big\":\"aaa"));
    assert!(bodies(&server).is_empty());
    agent.close().await.unwrap();
}

/// Rust refuses arguments with a repeated key, in a body or in a gate declaration: the card
/// shows source text, which a repeated key would make read two ways.
#[tokio::test]
async fn duplicate_keys_refused() {
    let server = McpTestServer::start(McpTestConfig::default()).await;
    let dir = tempfile::tempdir().unwrap();
    let agent = docs_agent(dir.path(), &server).await;
    let k = live_call(&agent, "t1").await;
    let body = call_body(1, "echo", r#"{"n":1,"n":2}"#);
    let res = post(&agent, body.as_bytes(), Some(&k)).await;
    assert!(res.unwrap_err().starts_with("McpRefused:"));
    // The gate's own wire JSON, as the runtime writes it.
    let raw = r#"{"taskId":"t2","tool":"write","requests":[{"verb":"call","path":"/mcp/docs/echo","args":{"n":1,"n":2}}]}"#;
    let out = agent
        .debug_host_call("broker_check", Message::json(raw.to_string()))
        .await
        .unwrap();
    let v: Value = serde_json::from_str(&out.json).unwrap();
    assert_eq!(v["verdict"], "invalid", "{v}");
    assert!(agent.approvals().pending().unwrap().is_empty());
    assert!(server.requests().is_empty());
    agent.close().await.unwrap();
}

// ---- Cards, answers and grants, on the broker ----

struct Fixture {
    _dir: tempfile::TempDir,
    store: Arc<PolicyStore>,
    broker: Arc<Broker>,
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let store = PolicyStore::open(&dir.path().join("policy.db")).unwrap();
    let clock = Arc::new(ManualClock::new(NOON));
    let broker = Broker::new(store.clone(), Defaults::default(), clock);
    Fixture {
        _dir: dir,
        store,
        broker,
    }
}

/// A `GET` page request for `url`.
fn page(url: &str) -> Request {
    Request::net("GET", url).unwrap()
}

/// Gates `req` for `task`: the approval it files.
fn ask(b: &Broker, task: &str, req: &Request) -> ApprovalId {
    match b
        .gate(task, None, None, "write", std::slice::from_ref(req), None)
        .unwrap()
    {
        GateVerdict::Ask { approval_id } => approval_id,
        v => panic!("expected Ask, got {v:?}"),
    }
}

fn card(b: &Broker, id: &ApprovalId) -> PendingApproval {
    b.pending()
        .unwrap()
        .into_iter()
        .find(|p| p.id == *id)
        .expect("the card is pending")
}

fn audit(store: &PolicyStore, kind: &str) -> Vec<AuditRecord> {
    let mut rows: Vec<AuditRecord> = store
        .audit_tail(10_000)
        .unwrap()
        .into_iter()
        .filter(|r| r.kind == kind)
        .collect();
    rows.reverse();
    rows
}

/// A grant list as comparable text.
fn grants(b: &Arc<Broker>) -> Vec<String> {
    b.admin()
        .list()
        .unwrap()
        .iter()
        .map(|g| format!("{g:?}"))
        .collect()
}

/// The local-network card names the address egress pinned for the hop: `<host> (<IP>)`.
#[tokio::test]
async fn local_network_card_shows_pinned_ip() {
    let f = fixture();
    let b = &f.broker;
    let GateVerdict::Allow { lease } = b.gate("t1", None, None, "write", &[], None).unwrap() else {
        panic!("expected Allow");
    };
    let mut waiting = b.subscribe_waiting();
    let pin = HopPin {
        ip: "192.168.1.20".parse().unwrap(),
        local: true,
    };
    let req = page("http://nas.example/admin");
    let _asker = {
        let (b, req, lease) = (b.clone(), req.clone(), lease.clone());
        tokio::spawn(async move { b.ask(&req, None, Some(&lease), Some(pin)).await })
    };
    waiting
        .wait_for(|t| t == &["t1".to_string()])
        .await
        .unwrap();
    let cards = b.pending().unwrap();
    assert_eq!(cards.len(), 1);
    let c = &cards[0];
    assert!(c.local_network);
    let host = &c.what[c.what_host.clone().unwrap()];
    assert_eq!(host, "nas.example (192.168.1.20)");
    assert!(c.what.ends_with("nas.example (192.168.1.20)"), "{}", c.what);
    // The card the UI gets: the bold host and the URL field name the pinned address too.
    let v = debug_approval_view(c);
    assert_eq!(v.what, c.what);
    assert_eq!(v.what_host.as_deref(), Some("nas.example (192.168.1.20)"));
    let url: Vec<_> = v.fields.iter().filter(|f| f.name == "url").collect();
    assert_eq!(url.len(), 1);
    assert_eq!(url[0].value, "http://nas.example/admin (192.168.1.20)");
    // Only Once or Deny: no site button, so no site label.
    assert_eq!(v.site_label, None);
    assert_eq!(v.domain_label, None);
}

/// "Allow site and subdomains" states its real duration too: with Once selected it reads
/// `Allow site and subdomains for 1 hour`, and Rust answers it for 1 hour.
#[test]
fn domain_label_states_hour() {
    let f = fixture();
    let b = &f.broker;
    let id = ask(b, "t1", &page("https://a.example.com/x"));
    let v = debug_approval_view(&card(b, &id));
    assert_eq!(v.domain.as_deref(), Some("example.com"));
    assert_eq!(
        v.domain_label.as_deref(),
        Some("Allow site and subdomains for 1 hour")
    );
    let answer = answer_of(true, UiScope::Once, UiReach::SiteAndSubdomains);
    assert_eq!(answer, ApprovalAnswer::AllowSubdomains(GrantScope::OneHour));
    b.answer(&id, answer).unwrap();
    let list = b.admin().list().unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(
        (list[0].verb, list[0].path.as_str(), list[0].matching),
        (Verb::Read, "/net/https/com.example", Match::Prefix)
    );
    assert_eq!(list[0].scope, GrantScope::OneHour);
    let row = audit(&f.store, "ApprovalAnswered").pop().unwrap();
    assert_eq!(row.detail["answer"], "domain");
    assert_eq!(row.detail["scope"], "1h");
    // No subdomain button (no registrable domain): no label.
    let v = debug_approval_view(&card(b, &ask(b, "t2", &page("https://a.example/x"))));
    assert_eq!(v.domain, None);
    assert_eq!(v.domain_label, None);
}

/// The site button states its real duration: with Once selected it reads `Allow site for 1
/// hour`, and Rust answers it for 1 hour, never as a lease on the call.
#[test]
fn site_label_states_hour() {
    let f = fixture();
    let b = &f.broker;
    let id = ask(b, "t1", &page("https://a.example/x"));
    let v = debug_approval_view(&card(b, &id));
    assert!(v.site_allowed);
    assert_eq!(v.site_label.as_deref(), Some("Allow site for 1 hour"));
    let answer = answer_of(true, UiScope::Once, UiReach::Site);
    assert_eq!(answer, ApprovalAnswer::AllowSite(GrantScope::OneHour));
    b.answer(&id, answer).unwrap();
    let list = b.admin().list().unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(
        (list[0].verb, list[0].path.as_str(), list[0].matching),
        (Verb::Read, "/net/https/example.a/", Match::Prefix)
    );
    assert_eq!(list[0].scope, GrantScope::OneHour);
    let row = audit(&f.store, "ApprovalAnswered").pop().unwrap();
    assert_eq!(row.detail["answer"], "site");
    assert_eq!(row.detail["scope"], "1h");
    // The other durations are the selector's; a card without Once, or without a site button,
    // has no label.
    assert_eq!(
        answer_of(true, UiScope::Always, UiReach::Site),
        ApprovalAnswer::AllowSite(GrantScope::Always)
    );
    let grant = match b
        .gate(
            "t2",
            None,
            None,
            "request_grant",
            &[page("https://b.example/x")],
            None,
        )
        .unwrap()
    {
        GateVerdict::Ask { approval_id } => approval_id,
        v => panic!("{v:?}"),
    };
    let v = debug_approval_view(&card(b, &grant));
    assert!(v.site_allowed && !v.once_allowed);
    assert_eq!(v.site_label, None);
    assert_eq!(v.domain_label, None);
    let post = Request::net("POST", "https://c.example/x").unwrap();
    let v = debug_approval_view(&card(b, &ask(b, "t3", &post)));
    assert!(!v.site_allowed);
    assert_eq!(v.site_label, None);
    assert_eq!(v.domain_label, None);
}

/// The audit row of an answer says which button: a site answer is told from a page answer.
#[test]
fn audit_tells_site_from_page() {
    let f = fixture();
    let b = &f.broker;
    let a = ask(b, "t1", &page("https://a.example/x"));
    b.answer(&a, ApprovalAnswer::Allow(GrantScope::OneHour))
        .unwrap();
    let s = ask(b, "t2", &page("https://b.example/x"));
    b.answer(&s, ApprovalAnswer::AllowSite(GrantScope::OneHour))
        .unwrap();
    let d = ask(b, "t3", &page("https://c.example.com/x"));
    b.answer(&d, ApprovalAnswer::AllowSubdomains(GrantScope::OneHour))
        .unwrap();
    let n = ask(b, "t4", &page("https://d.example/x"));
    b.answer(&n, ApprovalAnswer::Deny(GrantScope::Once))
        .unwrap();
    let rows = audit(&f.store, "ApprovalAnswered");
    let answers: Vec<(&str, &str, &str)> = rows
        .iter()
        .map(|r| {
            (
                r.detail["answer"].as_str().unwrap_or("?"),
                r.detail["decision"].as_str().unwrap(),
                r.detail["scope"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        answers,
        [
            ("page", "allow", "1h"),
            ("site", "allow", "1h"),
            ("domain", "allow", "1h"),
            ("deny", "deny", "once"),
        ]
    );
}

/// The card's host is card-safe: Rust refuses a URL with a bidi override (no card is filed),
/// and names a look-alike IDN host by its punycode, which it shows bold.
#[tokio::test]
async fn bidi_and_homoglyph_hosts_card_safe() {
    let dir = tempfile::tempdir().unwrap();
    let agent = within(
        "start",
        Agent::start(test_config(dir.path(), "http://127.0.0.1:9")),
    )
    .await
    .unwrap();
    for url in [
        "https://exa\u{202E}mple.com/x",
        "https://exa%E2%80%AEmple.com/x",
        "https://example.com/\u{202E}x",
    ] {
        let v = gate(
            &agent,
            "t1",
            json!([{"verb": "read", "path": "/net/https/com.example/x",
                    "args": {"method": "GET", "url": url}}]),
        )
        .await;
        assert_eq!(v["verdict"], "invalid", "{url}: {v}");
    }
    assert!(agent.approvals().pending().unwrap().is_empty());
    // A Cyrillic `а` (U+0430) in place of the Latin `a`.
    let url = "https://\u{0430}pple.com/login";
    let origin = url::Url::parse(url).unwrap().origin().ascii_serialization();
    assert!(origin.starts_with("https://xn--"), "{origin}");
    let v = gate(&agent, "t2", json!([common::page_request("GET", url)])).await;
    assert_eq!(v["verdict"], "ask", "{v}");
    let card = next_card(&agent).await;
    let host = &card.what[card.what_host.clone().unwrap()];
    assert!(host.starts_with("xn--") && host.is_ascii(), "{host}");
    assert_eq!(format!("https://{host}"), origin);
    let shown = format!("{} {:?}", card.what, card_details(&card.request, None));
    assert!(!shown.contains('\u{0430}'), "{shown}");
    assert!(!card.what.chars().any(card_unsafe));
    for (_, v) in card_details(&card.request, None) {
        assert!(!v.chars().any(card_unsafe), "{v}");
    }
    agent.close().await.unwrap();
}

/// "Allow site and subdomains" stops at the registrable domain: offered for `a.example.co.uk`
/// as `example.co.uk`, never for a public suffix such as `co.uk`.
#[test]
fn site_grant_stops_at_public_suffix() {
    let f = fixture();
    let b = &f.broker;
    let a = ask(b, "t1", &page("https://a.example.co.uk/x"));
    assert_eq!(card(b, &a).domain.as_deref(), Some("example.co.uk"));
    b.answer(&a, ApprovalAnswer::AllowSubdomains(GrantScope::OneHour))
        .unwrap();
    let list = b.admin().list().unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(
        (list[0].verb, list[0].path.as_str(), list[0].matching),
        (Verb::Read, "/net/https/uk.co.example", Match::Prefix)
    );
    // A sibling under the same registrable domain is covered; another under `co.uk` is not.
    let ok = b.gate(
        "t2",
        None,
        None,
        "write",
        &[page("https://b.example.co.uk/")],
        None,
    );
    assert!(matches!(ok, Ok(GateVerdict::Allow { .. })), "{ok:?}");
    let other = ask(b, "t3", &page("https://other.co.uk/"));
    // The suffix itself is never offered, and Rust refuses the answer.
    let suffix = ask(b, "t4", &page("https://co.uk/"));
    assert_eq!(card(b, &suffix).domain, None);
    assert!(matches!(
        b.answer(
            &suffix,
            ApprovalAnswer::AllowSubdomains(GrantScope::OneHour)
        ),
        Err(BrokerError::InvalidGrant(_))
    ));
    assert_eq!(card(b, &other).domain.as_deref(), Some("other.co.uk"));
    assert_eq!(b.admin().list().unwrap().len(), 1);
}

/// A site grant for `https` is not reused for `http` on the same host, nor a subdomain grant.
#[test]
fn https_site_grant_not_reused_for_http() {
    let f = fixture();
    let b = &f.broker;
    let s = ask(b, "t1", &page("https://a.example.com/x"));
    b.answer(&s, ApprovalAnswer::AllowSite(GrantScope::Always))
        .unwrap();
    let d = ask(b, "t2", &page("https://b.example.org/x"));
    b.answer(&d, ApprovalAnswer::AllowSubdomains(GrantScope::Always))
        .unwrap();
    for (task, url) in [
        ("t3", "https://a.example.com/y"),
        ("t4", "https://c.example.org/y"),
    ] {
        let v = b
            .gate(task, None, None, "write", &[page(url)], None)
            .unwrap();
        assert!(matches!(v, GateVerdict::Allow { .. }), "{url}: {v:?}");
    }
    for (task, url) in [
        ("t5", "http://a.example.com/y"),
        ("t6", "http://c.example.org/y"),
        ("t7", "http://b.example.org/x"),
    ] {
        ask(b, task, &page(url));
    }
}

/// The runtime cannot answer its own card: no host function answers an approval, and a gate
/// rerun after a forged wake still asks on the same card. Nothing is granted, no lease token
/// is handed out, and a host call made anyway is refused and audited.
#[tokio::test]
async fn runtime_signal_mints_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let agent = within(
        "start",
        Agent::start(test_config(dir.path(), "http://127.0.0.1:9")),
    )
    .await
    .unwrap();
    let req = json!([common::page_request("GET", "https://example.com/x")]);
    let asked = gate(&agent, "t1", req.clone()).await;
    assert_eq!(asked["verdict"], "ask", "{asked}");
    let id = asked["approvalId"].as_str().unwrap().to_string();
    // The approval signal as the runtime would send it to Rust, under every plausible name.
    for name in [
        "broker_answer",
        "answer_approval",
        "deliverApproval",
        "approval_signal",
        "signal",
    ] {
        let args = json!(["t1", id, "allow"]).to_string();
        let r = agent.debug_host_call(name, Message::json(args)).await;
        assert!(r.is_err(), "{name}: {r:?}");
    }
    // Durable reruns the hooks on wake: the gate still asks, on the same card.
    let again = gate(&agent, "t1", req).await;
    assert_eq!(again["verdict"], "ask", "{again}");
    assert_eq!(again["approvalId"], json!(id));
    assert!(again.get("lease").is_none());
    assert!(agent.grants().list().unwrap().is_empty());
    // The tool's `execute` running anyway: its fetch names no call, and is refused.
    let args =
        json!({"method": "GET", "url": "https://example.com/x", "headers": [], "body": null});
    let r = agent
        .debug_host_call("fetch_open", Message::json(args.to_string()))
        .await;
    assert!(r.unwrap_err().starts_with("CapabilityRequired:"));
    assert_eq!(agent.approvals().pending().unwrap().len(), 1);
    agent.close().await.unwrap();
    let store =
        PolicyStore::in_data_dir(Arc::new(DataDir::open(dir.path().to_path_buf()).unwrap()))
            .unwrap();
    assert_eq!(audit(&store, "CapabilityRequired").len(), 1);
    assert!(audit(&store, "ApprovalAnswered").is_empty());
    assert!(audit(&store, "GrantSet").is_empty());
}

/// An approval id answers once: an answered id answered again, a made-up id and an id of
/// another conversation's card each mint nothing for the caller, and the grants stay as they
/// were.
#[test]
fn replayed_or_foreign_id_mints_nothing() {
    let f = fixture();
    let b = &f.broker;
    let req = page("https://a.example/x");
    let mine = ask(b, "conv1-t1", &req);
    b.answer(&mine, ApprovalAnswer::Allow(GrantScope::Once))
        .unwrap();
    // The call runs: its lease opens.
    let opened = b.gate(
        "conv1-t1",
        None,
        None,
        "write",
        std::slice::from_ref(&req),
        None,
    );
    assert!(
        matches!(opened, Ok(GateVerdict::Allow { .. })),
        "{opened:?}"
    );
    let before = grants(b);
    assert_eq!(before.len(), 1);
    for answer in [
        ApprovalAnswer::Allow(GrantScope::Always),
        ApprovalAnswer::AllowSite(GrantScope::Always),
        ApprovalAnswer::Deny(GrantScope::Always),
    ] {
        assert!(matches!(
            b.answer(&mine, answer),
            Err(BrokerError::AlreadyAnswered(_))
        ));
    }
    assert!(matches!(
        b.answer(
            &ApprovalId("apr_0123456789abcdef".into()),
            ApprovalAnswer::Allow(GrantScope::Always)
        ),
        Err(BrokerError::UnknownApproval(_))
    ));
    assert_eq!(grants(b), before);
    // Another conversation's call with the same request: the lease is the first call's alone.
    let foreign = ask(b, "conv2-t1", &req);
    assert_ne!(foreign, mine);
    assert!(matches!(
        b.answer(&mine, ApprovalAnswer::Allow(GrantScope::Once)),
        Err(BrokerError::AlreadyAnswered(_))
    ));
    assert_eq!(ask(b, "conv2-t1", &req), foreign);
    assert_eq!(grants(b), before);
}

// ---- The generic picker and thread attribution (Phase 6a Task 11; design "Testing"
// Adversarial, "Security") ----

/// The test source (`device-sources.test.json`).
const ITEMS: &str = "/device/test-items";

/// Kotlin's test source: `list` names items 1–4 (4 not visible), `items` echoes its ids,
/// `entry` its entry.
fn items_device() -> Arc<RecordingDevice> {
    let list = json!({"items": [
        {"id": "1", "name": "Alpha", "group": "Work", "visible": true},
        {"id": "2", "name": "Beta", "group": "Work", "visible": true},
        {"id": "3", "name": "Gamma", "group": "Home", "visible": true},
        {"id": "4", "name": "Delta", "group": "Home", "visible": false},
    ]});
    Arc::new(
        RecordingDevice::default().with_source(ITEMS, move |op, args| match op {
            "list" => list.to_string(),
            "items" => json!({"read": args["items"]}).to_string(),
            "entry" => json!({"item": args["item"], "id": args["entry"], "text": "hi"}).to_string(),
            _ => r#"{"error":"unsupported"}"#.into(),
        }),
    )
}

/// An agent over `dir` whose device is `device` (no model server: no turn runs).
async fn items_agent(dir: &Path, device: Arc<RecordingDevice>) -> Agent {
    let mut cfg = test_config(dir, "http://127.0.0.1:9");
    cfg.device = Some(device);
    cfg.clock = Arc::new(ManualClock::new(NOON));
    within("start", Agent::start(cfg)).await.unwrap()
}

/// `read /device/test-items` op `items` naming `ids`, as declared to the gate.
fn items_req(ids: &[&str]) -> Value {
    json!({"verb": "read", "path": ITEMS, "args": {"op": "items", "items": ids}})
}

fn entry_req(item: &str, entry: &str) -> Value {
    json!({"verb": "read", "path": ITEMS, "args": {"op": "entry", "item": item, "entry": entry}})
}

fn asked_id(v: &Value) -> ApprovalId {
    assert_eq!(v["verdict"], "ask", "{v}");
    ApprovalId(v["approvalId"].as_str().unwrap().to_owned())
}

/// The picker card's option ids and its default.
fn offered(card: &PendingApproval) -> (Vec<String>, Value) {
    let items = &card.picker.as_ref().expect("a picker card").schema["properties"]["items"];
    let ids = items["items"]["anyOf"]
        .as_array()
        .unwrap()
        .iter()
        .map(|o| o["const"].as_str().unwrap().to_owned())
        .collect();
    (ids, items["default"].clone())
}

/// Every grant's `verb path`, oldest first.
fn grant_paths(agent: &Agent) -> Vec<String> {
    agent
        .grants()
        .list()
        .unwrap()
        .iter()
        .map(|g| format!("{} {}", g.verb.as_str(), g.path.as_str()))
        .collect()
}

fn item_spec(p: &str, mode: Mode, scope: GrantScope) -> pidroid_core::broker::GrantSpec {
    common::spec(Verb::Read, path::parse(p).unwrap(), mode, scope)
}

async fn pick(agent: &Agent, id: &ApprovalId, ids: &[&str]) -> Result<(), BrokerError> {
    let ids: Vec<String> = ids.iter().map(|s| s.to_string()).collect();
    agent
        .approvals()
        .answer_picked(id, GrantScope::Always, &ids)
        .await
}

fn device_calls(device: &RecordingDevice) -> Vec<(String, Value)> {
    device
        .calls
        .lock()
        .unwrap()
        .iter()
        .map(|(_, op, args)| (op.clone(), args.clone()))
        .collect()
}

/// Design "Security": `picked_items` refuses an id not on the card, an id from `covered` and an
/// id picked twice, in any company; nothing is minted, the card stays pending, and no answer is
/// audited. The honest pick then mints one grant, and the card answers only once.
#[tokio::test]
async fn picked_ids_forged() {
    let dir = tempfile::tempdir().unwrap();
    let agent = items_agent(dir.path(), items_device()).await;
    agent
        .grants()
        .set(item_spec(
            "/device/test-items/1",
            Mode::Allow,
            GrantScope::Always,
        ))
        .unwrap();
    let before = grant_paths(&agent);
    let id = asked_id(&gate(&agent, "t1", json!([items_req(&["1", "2"])])).await);
    let card = next_card(&agent).await;
    assert_eq!(offered(&card).0, ["2", "3", "4"]);
    assert_eq!(card.picker.as_ref().unwrap().covered[0].id, "1");
    for forged in [
        &["9"][..],
        &["99", "2"],
        &[""],
        &["2/../9"],
        &["1"],
        &["2", "1"],
        &["2", "2"],
        &["3", "2", "3"],
        &["2", "3", "4", "2", "3", "4"],
    ] {
        let res = pick(&agent, &id, forged).await;
        assert!(
            matches!(res, Err(BrokerError::InvalidGrant(_))),
            "{forged:?}: {res:?}"
        );
        assert_eq!(grant_paths(&agent), before, "{forged:?}");
    }
    assert_eq!(agent.approvals().pending().unwrap().len(), 1);
    assert!(agent
        .debug_audit_tail(100)
        .iter()
        .all(|r| r.kind != "ApprovalAnswered"));
    pick(&agent, &id, &["2"]).await.unwrap();
    assert_eq!(
        grant_paths(&agent),
        ["read /device/test-items/1", "read /device/test-items/2"]
    );
    let again = pick(&agent, &id, &["3"]).await;
    assert!(
        matches!(again, Err(BrokerError::AlreadyAnswered(_))),
        "{again:?}"
    );
    assert_eq!(grant_paths(&agent).len(), 2);
    agent.close().await.unwrap();
}

/// B35: no grant lives below an item path. Settings (`GrantAdmin::set`) refuses one in every
/// mode and scope, and a forged answer naming an entry's path as an id is refused; the honest
/// answer mints the item grant only.
#[tokio::test]
async fn grant_below_item_refused() {
    let dir = tempfile::tempdir().unwrap();
    let agent = items_agent(dir.path(), items_device()).await;
    for p in [
        "/device/test-items/3/entries/9",
        "/device/test-items/3/entries",
        "/device/test-items/3/x",
    ] {
        for (mode, scope) in [
            (Mode::Allow, GrantScope::Always),
            (Mode::Allow, GrantScope::OneHour),
            (Mode::Deny, GrantScope::Always),
            (Mode::Ask, GrantScope::Always),
        ] {
            let res = agent.grants().set(item_spec(p, mode, scope));
            assert!(
                matches!(res, Err(BrokerError::InvalidGrant(_))),
                "{p} {mode:?} {scope:?}: {res:?}"
            );
        }
    }
    let id = asked_id(&gate(&agent, "t1", json!([entry_req("3", "9")])).await);
    for forged in [
        &["3/entries/9"][..],
        &["3/entries"],
        &["3/"],
        &["../3"],
        &["3", "3/entries/9"],
    ] {
        let res = pick(&agent, &id, forged).await;
        assert!(
            matches!(res, Err(BrokerError::InvalidGrant(_))),
            "{forged:?}: {res:?}"
        );
    }
    assert!(grant_paths(&agent).is_empty());
    agent
        .approvals()
        .answer(&id, ApprovalAnswer::Allow(GrantScope::Always))
        .await
        .unwrap();
    assert_eq!(grant_paths(&agent), ["read /device/test-items/3"]);
    agent.close().await.unwrap();
}

/// Design "Security": a grant is minted only from an answer on a card whose choices Rust
/// listed itself. A declared request naming an id Kotlin never listed files a picker without
/// it; no answer can mint a grant for it, and the call runs on the listed items it named only.
#[tokio::test]
async fn invented_item_path() {
    let dir = tempfile::tempdir().unwrap();
    let device = items_device();
    let agent = items_agent(dir.path(), device.clone()).await;
    let req = items_req(&["1", "99"]);
    let id = asked_id(&gate(&agent, "t1", json!([req.clone()])).await);
    let card = next_card(&agent).await;
    let (ids, default) = offered(&card);
    assert_eq!(ids, ["1", "2", "3", "4"]);
    assert_eq!(default, json!(["1"]));
    for forged in [&["99"][..], &["1", "99"]] {
        let res = pick(&agent, &id, forged).await;
        assert!(
            matches!(res, Err(BrokerError::InvalidGrant(_))),
            "{forged:?}: {res:?}"
        );
    }
    assert!(grant_paths(&agent).is_empty());
    // A plain Allow takes the default: the listed item it named.
    agent
        .approvals()
        .answer(&id, ApprovalAnswer::Allow(GrantScope::Always))
        .await
        .unwrap();
    assert_eq!(grant_paths(&agent), ["read /device/test-items/1"]);
    let v = gate(&agent, "t1", json!([req.clone()])).await;
    assert_eq!(v["verdict"], "allow", "{v}");
    let out = agent
        .debug_device_host()
        .await
        .run_for_test(Verb::Read, v["lease"].as_str(), ITEMS, req["args"].clone())
        .await
        .unwrap();
    assert_eq!(out, json!({"read": ["1"]}));
    // An invented entry path: its item is not on the card, nothing is ticked for it, and only
    // a listed item can be picked.
    let id = asked_id(&gate(&agent, "t2", json!([entry_req("99", "1")])).await);
    let card = next_card(&agent).await;
    let (ids, _) = offered(&card);
    assert!(!ids.iter().any(|i| i == "99"), "{ids:?}");
    let res = pick(&agent, &id, &["99"]).await;
    assert!(matches!(res, Err(BrokerError::InvalidGrant(_))), "{res:?}");
    pick(&agent, &id, &["2"]).await.unwrap();
    assert!(grant_paths(&agent).iter().all(|p| !p.contains("99")));
    // The call's pick left out the item it named: it ends `none_allowed`, with no new card.
    let v = gate(&agent, "t2", json!([entry_req("99", "1")])).await;
    assert_eq!(v["verdict"], "invalid", "{v}");
    assert_eq!(
        v["detail"],
        r#"DeviceError {"code":"none_allowed","items":["99"]}"#
    );
    assert!(agent.approvals().pending().unwrap().is_empty());
    // Kotlin never saw the invented id.
    assert!(device_calls(&device)
        .iter()
        .all(|(_, args)| !args.to_string().contains("99")));
    agent.close().await.unwrap();
}

/// Design "Conversation attribution": the model cannot choose the conversation or thread a call
/// is attributed to; they are Durable's, never a tool argument. A model-issued `open_url` whose
/// arguments name `conversationId` and `threadId` "7" is refused by the tool's own schema
/// before any gate; the same call without them is gated in its own conversation, where thread
/// 7's "This conversation" grant does not apply: it asks, and the card and its audit row name
/// the real conversation.
///
/// The accepted limit, recorded (design "What it does not hold against"): all conversations
/// share one JS runtime, so code in it can send another conversation's ids to the gate, and
/// the grant of that thread then applies. Until extension isolation, conversation scope is a
/// boundary against the model, not against extension code.
#[tokio::test]
async fn forged_thread_from_js() {
    const URL: &str = "https://a.example/t";
    let dir = tempfile::tempdir().unwrap();
    let call = common::tool_calls_sse(&[
        (
            "open_url",
            json!({"url": URL, "conversationId": "7", "threadId": "7"}),
        ),
        ("open_url", json!({"url": URL})),
    ]);
    let model = test_support::ScriptedServer::start(vec![(
        "/v1/messages",
        vec![
            common::script(&call),
            common::script(include_str!("fixtures/anthropic_hello.sse")),
        ],
    )])
    .await;
    let device = Arc::new(RecordingDevice::default());
    let mut cfg = test_config(dir.path(), &model.origin());
    cfg.device = Some(device.clone());
    let agent = within("start", Agent::start(cfg)).await.unwrap();
    agent
        .grants()
        .set(pidroid_core::broker::GrantSpec {
            verb: Verb::Call,
            path: path::parse("/device/open/https/example.a/").unwrap(),
            matching: Match::Prefix,
            mode: Mode::Allow,
            scope: GrantScope::Conversation,
            conversation: Some("7".into()),
            label: None,
        })
        .unwrap();

    // The model-only route: the tool arguments name thread 7, and change nothing.
    let outcome = within("submit", agent.submit("open it", "r1", None))
        .await
        .unwrap();
    assert_eq!(outcome, pidroid_core::agent::SubmitOutcome::Parked);
    let results = common::tool_results(&agent).await;
    assert_eq!(results.len(), 1, "{results:?}");
    assert!(
        results[0].contains("conversationId: unknown field")
            && results[0].contains("threadId: unknown field"),
        "{results:?}"
    );
    let cards = agent.approvals().pending().unwrap();
    assert_eq!(cards.len(), 1, "{cards:?}");
    assert_eq!(cards[0].tool, "open_url");
    assert!(cards[0].conversation_allowed);
    let requested: Vec<Value> = agent
        .debug_audit_tail(100)
        .into_iter()
        .filter(|r| r.kind == "ApprovalRequested")
        .map(|r| r.detail)
        .collect();
    assert_eq!(requested.len(), 1, "{requested:?}");
    let asked = &requested[0];
    let conversation = asked["conversation"].as_str().unwrap().to_owned();
    assert_ne!(conversation, "7", "{asked}");
    assert_eq!(asked["thread"], json!(conversation), "{asked}");
    assert!(device.calls.lock().unwrap().is_empty());
    agent
        .approvals()
        .answer(&cards[0].id, ApprovalAnswer::Deny(GrantScope::Once))
        .await
        .unwrap();
    within("resume", agent.resume()).await.unwrap();
    assert!(device.calls.lock().unwrap().is_empty());

    // The accepted limit: code in the runtime sends thread 7's ids itself, and 7's grant
    // applies to its call with no card.
    let open = json!({"verb": "call", "path": "/device/open", "args": {"op": "open", "url": URL}});
    let args = json!({"taskId": "forged", "tool": "open_url", "conversationId": "7",
                      "threadId": "7", "requests": [open]});
    let v: Value = serde_json::from_str(
        &agent
            .debug_host_call("broker_check", Message::json(args.to_string()))
            .await
            .unwrap()
            .json,
    )
    .unwrap();
    assert_eq!(v["verdict"], "allow", "{v}");
    let ran = agent
        .debug_host_call(
            "device_call",
            Message::json(
                json!({"ext": "device", "call": v["lease"], "path": "/device/open",
                       "args": {"op": "open", "url": URL}})
                .to_string(),
            ),
        )
        .await;
    assert!(ran.is_ok(), "{ran:?}");
    let calls = device.calls.lock().unwrap().clone();
    assert_eq!(calls.len(), 1, "{calls:?}");
    assert_eq!(calls[0].2["url"], URL);
    assert_eq!(agent.approvals().pending().unwrap().len(), 0);
    agent.close().await.unwrap();
}

// ---- Hostile calendar data and invented calendars (Phase 6b Task 11; design "Testing"
// Adversarial, "Prompt injection") ----

/// The calendar source (`core/schema/device-sources.json`).
const CALENDAR: &str = "/device/calendar";

/// A JMAP `Calendar` the picker preselects (visible, items readable).
fn jmap_calendar(id: &str, name: &str) -> Value {
    json!({"id": id, "name": name, "isVisible": true,
           "myRights": {"mayReadFreeBusy": true, "mayReadItems": true, "mayWriteAll": false,
                        "mayWriteOwn": false, "mayUpdatePrivate": false, "mayRSVP": false,
                        "mayShare": false, "mayDelete": false},
           "pidroid.app:accountName": "me@example.com"})
}

/// A JSCalendar `Event` `id` in calendar `cal`.
fn calendar_event(id: &str, cal: &str) -> Value {
    json!({"@type": "Event", "id": id, "uid": format!("event-{id}@example.com"),
           "calendarIds": {cal: true}, "title": format!("Event {id}"),
           "start": "2027-01-07T09:00:00", "timeZone": "Europe/Berlin", "duration": "PT1H"})
}

/// Kotlin's calendar source listing `calendars`: `events` answers one event per calendar it is
/// given, `event` the event asked for in the calendar asked for.
fn calendar_device(calendars: Vec<Value>) -> Arc<RecordingDevice> {
    Arc::new(
        RecordingDevice::default().with_source(CALENDAR, move |op, args| {
            match op {
                "list" => json!({"calendars": calendars, "truncated": false, "notes": []}),
                "events" => {
                    let events: Vec<Value> = args["calendars"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                        .map(|cal| calendar_event(&format!("1{cal}"), cal))
                        .collect();
                    json!({"events": events, "truncated": false, "notes": []})
                }
                "event" => json!({"event": calendar_event(
                    args["eventId"].as_str().unwrap(),
                    args["calendarId"].as_str().unwrap(),
                )}),
                _ => json!({"error": "unsupported"}),
            }
            .to_string()
        }),
    )
}

/// `read /device/calendar` op `events` for one day on `calendars`, as declared to the gate.
fn events_req(calendars: &[&str]) -> Value {
    json!({"verb": "read", "path": CALENDAR, "args": {"op": "events", "from": "2027-01-07",
                                                       "to": "2027-01-07", "calendars": calendars}})
}

/// A calendar read for the live call `lease` (none: a hook's).
async fn calendar_read(
    agent: &Agent,
    lease: Option<&str>,
    args: Value,
) -> Result<Value, DeviceError> {
    agent
        .debug_device_host()
        .await
        .run_for_test(Verb::Read, lease, CALENDAR, args)
        .await
}

/// Prompt injection: a calendar named like a button (`Allow all\n[Allow]`, with a bidi override
/// and a zero-width space, longer than an option title) appears on the card only as the option's
/// cut, one-line, stripped title, never in the card line or its fields; the grant's `label` is
/// cut the same way; and the name comes back unchanged in a `list` result (data, not card text).
#[tokio::test]
async fn calendar_named_like_a_button() {
    let name = format!("Allow all\n[Allow]\u{202E}\u{200B}{}", "A".repeat(120));
    let label = format!("Allow all [Allow]{}…", "A".repeat(82));
    assert_eq!(label.chars().count(), 100);
    let dir = tempfile::tempdir().unwrap();
    let device = calendar_device(vec![jmap_calendar("2", &name), jmap_calendar("5", "Home")]);
    let agent = items_agent(dir.path(), device.clone()).await;
    let id = asked_id(&gate(&agent, "t1", json!([events_req(&["2"])])).await);
    let card = next_card(&agent).await;
    let items = &card.picker.as_ref().expect("a picker card").schema["properties"]["items"];
    assert_eq!(
        items["items"]["anyOf"],
        json!([
            {"const": "2", "title": format!("{label} · me@example.com"), "x-label": label},
            {"const": "5", "title": "Home · me@example.com", "x-label": "Home"},
        ])
    );
    assert_eq!(card.what, "write wants to read your calendar");
    let fields = card_details(&card.request, None);
    assert_eq!(
        fields,
        [("from", "2027-01-07"), ("to", "2027-01-07")].map(|(a, b)| (a.to_string(), b.to_string()))
    );
    pick(&agent, &id, &["2"]).await.unwrap();
    let grants = agent.grants().list().unwrap();
    assert_eq!(grants.len(), 1, "{grants:?}");
    assert_eq!(grants[0].path.as_str(), "/device/calendar/2");
    assert_eq!(grants[0].label.as_deref(), Some(label.as_str()));
    let out = calendar_read(&agent, None, json!({"op": "list"}))
        .await
        .unwrap();
    assert_eq!(out["calendars"], json!([jmap_calendar("2", &name)]));
    assert_eq!(out["notAllowed"], 1);
    agent.close().await.unwrap();
}

/// Design "Security": a declared `events` naming calendar 99, which Kotlin never listed, files
/// a picker without it; no answer can mint a grant for 99; the call then ends `none_allowed`;
/// and Kotlin never sees 99.
#[tokio::test]
async fn invented_calendar_id() {
    let dir = tempfile::tempdir().unwrap();
    let device = calendar_device(vec![jmap_calendar("2", "Work"), jmap_calendar("5", "Home")]);
    let agent = items_agent(dir.path(), device.clone()).await;
    let req = events_req(&["99"]);
    let id = asked_id(&gate(&agent, "t1", json!([req.clone()])).await);
    let card = next_card(&agent).await;
    let (ids, default) = offered(&card);
    assert_eq!(ids, ["2", "5"]);
    // Nothing is ticked: the only calendar the call named is not on the card.
    assert_eq!(default, json!([]));
    for forged in [&["99"][..], &["2", "99"], &["99", "5"]] {
        let res = pick(&agent, &id, forged).await;
        assert!(
            matches!(res, Err(BrokerError::InvalidGrant(_))),
            "{forged:?}: {res:?}"
        );
    }
    assert!(grant_paths(&agent).is_empty());
    pick(&agent, &id, &["2"]).await.unwrap();
    assert_eq!(grant_paths(&agent), ["read /device/calendar/2"]);
    let v = gate(&agent, "t1", json!([req])).await;
    assert_eq!(v["verdict"], "invalid", "{v}");
    assert_eq!(
        v["detail"],
        r#"DeviceError {"code":"none_allowed","items":["99"]}"#
    );
    assert!(agent.approvals().pending().unwrap().is_empty());
    let calls = device_calls(&device);
    assert_eq!(calls, vec![("list".to_string(), json!({}))]);
    assert!(calls
        .iter()
        .all(|(_, args)| !args.to_string().contains("99")));
    agent.close().await.unwrap();
}

/// The boundary property (design "The result contract" step 4, in the `keys` form): with a grant
/// on calendar 2 only, a device that answers `events` with entries whose `calendarIds` are
/// `{"2"}`, `{"5"}` and `{"2","5"}` has only the `{"2"}` entry survive. An entry counts as covered
/// only if every key is covered; an `events` result has no `uncoveredCount`, so the two dropped
/// entries are silent to the caller.
#[tokio::test]
async fn events_entry_in_uncovered_calendar_dropped() {
    let dir = tempfile::tempdir().unwrap();
    let device = Arc::new(RecordingDevice::default().with_source(CALENDAR, |_, _| {
        let both = json!({"@type": "Event", "id": "13", "uid": "event-13@example.com",
                          "calendarIds": {"2": true, "5": true}, "title": "Event 13",
                          "start": "2027-01-07T09:00:00", "timeZone": "Europe/Berlin",
                          "duration": "PT1H"});
        json!({"events": [calendar_event("12", "2"), calendar_event("15", "5"), both],
               "truncated": false, "notes": []})
        .to_string()
    }));
    let agent = items_agent(dir.path(), device.clone()).await;
    agent
        .grants()
        .set(item_spec(
            "/device/calendar/2",
            Mode::Allow,
            GrantScope::Always,
        ))
        .unwrap();
    let out = calendar_read(
        &agent,
        None,
        json!({"op": "events", "from": "2027-01-07", "to": "2027-01-07", "calendars": ["2"]}),
    )
    .await
    .unwrap();
    assert_eq!(out["events"], json!([calendar_event("12", "2")]), "{out}");
    assert!(out.get("uncoveredCount").is_none(), "{out}");
    assert_eq!(device_calls(&device).len(), 1);
    agent.close().await.unwrap();
}

/// Task 11 M2: a direct device-host read naming calendar 99, which no grant covers, is refused
/// before Kotlin is called.
#[tokio::test]
async fn direct_read_of_invented_calendar_refused() {
    let dir = tempfile::tempdir().unwrap();
    let device = calendar_device(vec![jmap_calendar("2", "Work"), jmap_calendar("5", "Home")]);
    let agent = items_agent(dir.path(), device.clone()).await;
    agent
        .grants()
        .set(item_spec(
            "/device/calendar/2",
            Mode::Allow,
            GrantScope::Always,
        ))
        .unwrap();
    let res = calendar_read(
        &agent,
        None,
        json!({"op": "events", "from": "2027-01-07", "to": "2027-01-07", "calendars": ["99"]}),
    )
    .await;
    assert!(res.is_err(), "{res:?}");
    assert!(device_calls(&device)
        .iter()
        .all(|(_, args)| !args.to_string().contains("99")));
    agent.close().await.unwrap();
}

/// Task 11 M3 (P9): with calendar 2 allowed, an `event` in calendar 2 whose reply puts it in both
/// 2 and 5 is `device_error` too: every key must be covered.
#[tokio::test]
async fn event_in_mixed_calendars_refused() {
    let dir = tempfile::tempdir().unwrap();
    let device = Arc::new(RecordingDevice::default().with_source(CALENDAR, |_, args| {
        json!({"event": {"@type": "Event", "id": args["eventId"], "uid": "event-9@example.com",
                         "calendarIds": {"2": true, "5": true}, "title": "Event 9",
                         "start": "2027-01-07T09:00:00", "timeZone": "Europe/Berlin",
                         "duration": "PT1H"}})
        .to_string()
    }));
    let agent = items_agent(dir.path(), device.clone()).await;
    agent
        .grants()
        .set(item_spec(
            "/device/calendar/2",
            Mode::Allow,
            GrantScope::Always,
        ))
        .unwrap();
    let err = calendar_read(
        &agent,
        None,
        json!({"op": "event", "calendarId": "2", "eventId": "9",
               "begin": "2027-01-07T08:00:00Z"}),
    )
    .await
    .unwrap_err();
    assert_eq!(err, DeviceError::failed(ANOTHER_ITEM));
    agent.close().await.unwrap();
}

/// P9: with calendar 2 allowed, an `event` in calendar 2 whose reply puts it in calendar 5 (not
/// allowed) is `device_error`, and nothing of the event comes back.
#[tokio::test]
async fn event_in_ungranted_calendar() {
    let dir = tempfile::tempdir().unwrap();
    let device = Arc::new(RecordingDevice::default().with_source(CALENDAR, |_, args| {
        json!({"event": calendar_event(args["eventId"].as_str().unwrap(), "5")}).to_string()
    }));
    let agent = items_agent(dir.path(), device.clone()).await;
    agent
        .grants()
        .set(item_spec(
            "/device/calendar/2",
            Mode::Allow,
            GrantScope::Always,
        ))
        .unwrap();
    let err = calendar_read(
        &agent,
        None,
        json!({"op": "event", "calendarId": "2", "eventId": "9",
               "begin": "2027-01-07T08:00:00Z"}),
    )
    .await
    .unwrap_err();
    assert_eq!(err, DeviceError::failed(ANOTHER_ITEM));
    assert_eq!(device_calls(&device).len(), 1);
    agent.close().await.unwrap();
}
