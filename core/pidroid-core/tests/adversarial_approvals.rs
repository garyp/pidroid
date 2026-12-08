//! Adversarial approvals (Phase 4 W3 C4; class B, the Rust part): what an approval card shows
//! is exactly what its answer grants and what is sent. The compromised runtime plays the
//! attacker with raw host calls (`broker_check`, `fetch_open`), as its own `fetch` and gate
//! would make them; every assertion is Rust-side evidence: the test server's log, pending
//! approvals and their card fields, grants and audit rows.

mod common;

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use common::{gate, lease, test_config, within};
use pidroid_core::agent::Agent;
use pidroid_core::broker::capability::{
    card_fields, card_unsafe, Capability, CapabilityRequest, Defaults, Params,
};
use pidroid_core::broker::{
    ApprovalAnswer, ApprovalId, Broker, BrokerError, GateVerdict, GrantScope, HopPin, ManualClock,
    PendingApproval, Target,
};
use pidroid_core::datadir::DataDir;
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

/// The card's `arguments` field ([`card_fields`]).
fn arguments(card: &PendingApproval) -> String {
    card_fields(&card.request)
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
        json!({"kind": "mcp", "server": "docs", "tool": "echo", "args": {"n": 1e30}}),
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
            r#"{{"taskId":"{task}","tool":"write","requests":[{{"kind":"mcp","server":"docs","tool":"echo","args":{args}}}]}}"#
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
    let raw = r#"{"taskId":"t2","tool":"write","requests":[{"kind":"mcp","server":"docs","tool":"echo","args":{"n":1,"n":2}}]}"#;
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
fn page(url: &str) -> CapabilityRequest {
    let origin = url::Url::parse(url).unwrap().origin().ascii_serialization();
    CapabilityRequest::new(
        Capability::Net { origin },
        Params::Net {
            method: "GET".into(),
            url: url.into(),
        },
    )
    .unwrap()
}

/// Gates `req` for `task`: the approval it files.
fn ask(b: &Broker, task: &str, req: &CapabilityRequest) -> ApprovalId {
    match b
        .gate(task, "write", std::slice::from_ref(req), None)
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
    let GateVerdict::Allow { lease } = b.gate("t1", "write", &[], None).unwrap() else {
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
    assert_eq!(list[0].capability.to_string(), "net:https://example.com");
    assert_eq!(list[0].target, Target::Subdomains);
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
    assert_eq!(list[0].capability.to_string(), "net:https://a.example");
    assert_eq!(list[0].target, Target::Any);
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
        .gate("t2", "request_grant", &[page("https://b.example/x")], None)
        .unwrap()
    {
        GateVerdict::Ask { approval_id } => approval_id,
        v => panic!("{v:?}"),
    };
    let v = debug_approval_view(&card(b, &grant));
    assert!(v.site_allowed && !v.once_allowed);
    assert_eq!(v.site_label, None);
    assert_eq!(v.domain_label, None);
    let post = CapabilityRequest::new(
        Capability::Net {
            origin: "https://c.example".into(),
        },
        Params::Net {
            method: "POST".into(),
            url: "https://c.example/x".into(),
        },
    )
    .unwrap();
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
        let origin = "https://example.com";
        let v = gate(
            &agent,
            "t1",
            json!([{"kind": "net", "origin": origin, "url": url}]),
        )
        .await;
        assert_eq!(v["verdict"], "invalid", "{url}: {v}");
    }
    assert!(agent.approvals().pending().unwrap().is_empty());
    // A Cyrillic `а` (U+0430) in place of the Latin `a`.
    let url = "https://\u{0430}pple.com/login";
    let origin = url::Url::parse(url).unwrap().origin().ascii_serialization();
    assert!(origin.starts_with("https://xn--"), "{origin}");
    let v = gate(
        &agent,
        "t2",
        json!([{"kind": "net", "origin": origin, "url": url}]),
    )
    .await;
    assert_eq!(v["verdict"], "ask", "{v}");
    let card = next_card(&agent).await;
    let host = &card.what[card.what_host.clone().unwrap()];
    assert!(host.starts_with("xn--") && host.is_ascii(), "{host}");
    assert_eq!(format!("https://{host}"), origin);
    let shown = format!("{} {:?}", card.what, card_fields(&card.request));
    assert!(!shown.contains('\u{0430}'), "{shown}");
    assert!(!card.what.chars().any(card_unsafe));
    for (_, v) in card_fields(&card.request) {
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
    assert_eq!(list[0].capability.to_string(), "net:https://example.co.uk");
    assert_eq!(list[0].target, Target::Subdomains);
    // A sibling under the same registrable domain is covered; another under `co.uk` is not.
    let ok = b.gate("t2", "write", &[page("https://b.example.co.uk/")], None);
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
        let v = b.gate(task, "write", &[page(url)], None).unwrap();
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
    let req =
        json!([{"kind": "net", "origin": "https://example.com", "url": "https://example.com/x"}]);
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
    let opened = b.gate("conv1-t1", "write", std::slice::from_ref(&req), None);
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
