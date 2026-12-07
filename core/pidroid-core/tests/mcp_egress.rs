//! MCP-aware egress (plan 2e Task 4; decisions 2, 3 and 11, Review Focus 1–3): a configured
//! endpoint needs no `net:` card, only allowlisted JSON-RPC methods are sent, every
//! `tools/call` is checked as `mcp:<server>/<tool>` with its real arguments, and the server's
//! own `readOnlyHint`s, read from `tools/list` answers as they stream to JS, are the read-only
//! defaults.
//!
//! Each test drives raw `fetch_open`/`fetch_read` through the agent's host table, as an
//! extension's own `fetch` would reach them.

mod common;

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use common::{gate, keyed_row, lease, net, test_config, within};
use pidroid_core::agent::{Agent, AgentConfig};
use pidroid_core::broker::capability::{Capability, Mode, Params};
use pidroid_core::broker::{ApprovalAnswer, GrantScope, GrantSpec, PendingApproval, Target};
use pidroid_core::datadir::DataDir;
use pidroid_core::egress::{AuthSlot, SecretBinding};
use pidroid_core::mcp::{Endpoint, McpServer, McpStore, MAX_OBSERVED_BYTES};
use pidroid_core::policy::PolicyStore;
use pidroid_core::runtime::Message;
use serde_json::{json, Value};
use test_support::{McpTestConfig, McpTestServer, ScriptedServer, Step};

/// No request reaches it; these agents make no model call.
const NO_SERVER: &str = "http://127.0.0.1:9";
/// Server `docs`'s endpoint, rewritten to the test server (a public origin to the policy).
const ENDPOINT: &str = "https://docs.test/mcp";
const ORIGIN: &str = "https://docs.test";
/// A test token, never a real one.
const TOKEN: &str = "test-token";

fn docs(url: &str) -> McpServer {
    McpServer {
        name: "docs".into(),
        url: url.into(),
        description: String::new(),
        on: true,
        local_network: false,
        ask_always: false,
        auth: None,
    }
}

/// Saves `server` to the data directory's `config/mcp.json`, as Settings would.
fn configure(dir: &Path, server: McpServer) {
    let mut store = McpStore::open(&dir.join("config")).unwrap();
    store.save(server, None).unwrap();
}

/// An agent over `dir` with `server` configured and `rewrites` added to the test config's.
async fn agent_with(dir: &Path, server: McpServer, edit: impl FnOnce(&mut AgentConfig)) -> Agent {
    configure(dir, server);
    let mut cfg = test_config(dir, NO_SERVER);
    // These tests drive egress alone: the `mcp-http` built-in's own connection would add requests.
    cfg.debug_mcp_off = true;
    edit(&mut cfg);
    within("start", Agent::start(cfg)).await.unwrap()
}

/// `server` as `docs` at [`ENDPOINT`], with `edit` applied to the stored server.
async fn docs_agent(
    dir: &Path,
    server: &McpTestServer,
    edit: impl FnOnce(&mut McpServer),
) -> Agent {
    let mut s = docs(ENDPOINT);
    edit(&mut s);
    let origin = server.origin();
    agent_with(dir, s, |cfg| {
        cfg.origin_rewrites.push((ORIGIN.into(), origin));
    })
    .await
}

fn rpc(id: u64, method: &str, params: Value) -> String {
    json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}).to_string()
}

fn call_body(id: u64, tool: &str, args: Value) -> String {
    rpc(id, "tools/call", json!({"name": tool, "arguments": args}))
}

/// One raw `fetch_open` (`body` as the attached buffer when given, naming `call` when given),
/// then its whole body read with `fetch_read`: `(status, text)`. `Err`: the message JS sees.
async fn fetch(
    agent: &Agent,
    method: &str,
    url: &str,
    headers: Value,
    body: Option<&str>,
    call: Option<&str>,
) -> Result<(u64, String), String> {
    let head = open(agent, method, url, headers, body, call).await?;
    let text = read_all(agent, head["id"].as_u64().unwrap()).await?;
    Ok((head["status"].as_u64().unwrap(), text))
}

/// Body `id`, read to its end with `fetch_read`.
async fn read_all(agent: &Agent, id: u64) -> Result<String, String> {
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
    Ok(String::from_utf8(out).unwrap())
}

/// `fetch_open` alone: the response's head (its body left unread).
async fn open(
    agent: &Agent,
    method: &str,
    url: &str,
    headers: Value,
    body: Option<&str>,
    call: Option<&str>,
) -> Result<Value, String> {
    open_bytes(agent, method, url, headers, body.map(str::as_bytes), call).await
}

/// [`open`] with a body of any bytes.
async fn open_bytes(
    agent: &Agent,
    method: &str,
    url: &str,
    headers: Value,
    body: Option<&[u8]>,
    call: Option<&str>,
) -> Result<Value, String> {
    let mut args = json!({"method": method, "url": url, "headers": headers, "body": null});
    let mut bufs = Vec::new();
    if let Some(b) = body {
        args["body"] = json!({"$buf": 0});
        bufs.push(b.to_vec());
    }
    if let Some(c) = call {
        args["call"] = json!(c);
    }
    let r = agent
        .debug_host_call(
            "fetch_open",
            Message {
                json: args.to_string(),
                bufs,
            },
        )
        .await?;
    Ok(serde_json::from_str(&r.json).unwrap())
}

fn json_headers() -> Value {
    json!([
        ["content-type", "application/json"],
        ["accept", "application/json, text/event-stream"]
    ])
}

/// POSTs `body` to [`ENDPOINT`].
async fn post(agent: &Agent, body: &str, call: Option<&str>) -> Result<(u64, String), String> {
    fetch(agent, "POST", ENDPOINT, json_headers(), Some(body), call).await
}

#[track_caller]
fn refused(r: Result<(u64, String), String>, code: &str) -> String {
    match r {
        Err(m) if m.starts_with(&format!("{code}:")) => m,
        other => panic!("expected {code}, got {other:?}"),
    }
}

/// The JSON-RPC message of a JSON or one-event SSE answer.
fn message(text: &str) -> Value {
    let json = match text.strip_prefix("event: message\ndata: ") {
        Some(rest) => rest.trim_end(),
        None => text,
    };
    serde_json::from_str(json).unwrap_or_else(|e| panic!("{e}: {text}"))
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

/// The lease token of a live tool call `task` that declared nothing.
async fn live_call(agent: &Agent, task: &str) -> String {
    let v = gate(agent, task, json!([])).await;
    assert_eq!(v["verdict"], "allow", "{v}");
    v["lease"].as_str().unwrap().to_string()
}

fn mcp_request(tool: &str, args: Value) -> Value {
    json!({"kind": "mcp", "server": "docs", "tool": tool, "args": args})
}

fn tool(name: &str, read_only: Option<bool>) -> Value {
    let mut t = json!({"name": name, "inputSchema": {"type": "object"}});
    if let Some(r) = read_only {
        t["annotations"] = json!({"readOnlyHint": r});
    }
    t
}

#[tokio::test]
async fn endpoint_needs_no_net_card_other_paths_do() {
    let server = McpTestServer::start(McpTestConfig::default()).await;
    let dir = tempfile::tempdir().unwrap();
    let agent = docs_agent(dir.path(), &server, |_| {}).await;
    let (status, text) = post(&agent, &rpc(1, "initialize", json!({})), None)
        .await
        .unwrap();
    assert_eq!(status, 200);
    assert_eq!(message(&text)["result"]["protocolVersion"], "2025-11-25");
    let other = fetch(
        &agent,
        "GET",
        &format!("{ORIGIN}/other"),
        json!([]),
        None,
        None,
    )
    .await;
    let m = refused(other, "CapabilityRequired");
    assert!(m.contains(&format!("net:{ORIGIN}")), "{m}");
    // Another query is another URL.
    let query = fetch(
        &agent,
        "POST",
        &format!("{ENDPOINT}?x=1"),
        json_headers(),
        Some(&rpc(2, "ping", json!({}))),
        None,
    )
    .await;
    refused(query, "CapabilityRequired");
    assert_eq!(server.requests().len(), 1);
    agent.close().await.unwrap();
}

/// Phase 2i (review I1): the provider check runs before the MCP check. A request tagged with a
/// configured provider that the endpoint is not on is refused `has no route`, one with an
/// unknown tag `is not configured`, both audited at the tag and with nothing sent; the same
/// request untagged still passes as MCP.
#[tokio::test]
async fn tagged_request_to_endpoint_refused_before_mcp() {
    let provider = keyed_row().expect("a keyed built-in row").id;
    let server = McpTestServer::start(McpTestConfig::default()).await;
    let dir = tempfile::tempdir().unwrap();
    let agent = docs_agent(dir.path(), &server, |_| {}).await;
    let tagged = |name: &str| {
        json!([
            ["content-type", "application/json"],
            ["accept", "application/json, text/event-stream"],
            ["x-pidroid-provider", name]
        ])
    };
    let body = rpc(1, "initialize", json!({}));
    for (name, text) in [
        (provider.as_str(), "has no route for this request"),
        ("custom-zz", "is not configured"),
    ] {
        let m = refused(
            fetch(&agent, "POST", ENDPOINT, tagged(name), Some(&body), None).await,
            "CapabilityDenied",
        );
        assert_eq!(
            m,
            format!("CapabilityDenied: {ORIGIN}: provider {name} {text}")
        );
    }
    assert!(server.requests().is_empty());
    let (status, _) = post(&agent, &body, None).await.unwrap();
    assert_eq!(status, 200);
    assert_eq!(server.requests().len(), 1);
    agent.close().await.unwrap();

    let places: Vec<String> =
        PolicyStore::in_data_dir(Arc::new(DataDir::open(dir.path().to_path_buf()).unwrap()))
            .unwrap()
            .audit_tail(10_000)
            .unwrap()
            .into_iter()
            .filter(|r| r.kind == "PlaceholderRefused")
            .map(|r| r.detail["place"].as_str().unwrap().to_string())
            .collect();
    assert_eq!(places, ["header:x-pidroid-provider"; 2]);
}

#[tokio::test]
async fn method_allowlist() {
    let server = McpTestServer::start(McpTestConfig::default()).await;
    let dir = tempfile::tempdir().unwrap();
    let agent = docs_agent(dir.path(), &server, |_| {}).await;
    for method in ["resources/read", "prompts/get"] {
        let m = refused(
            post(&agent, &rpc(1, method, json!({})), None).await,
            "McpRefused",
        );
        assert_eq!(
            m,
            format!("McpRefused: PiDroid does not send {method} to MCP servers")
        );
    }
    let array = format!("[{}]", rpc(1, "ping", json!({})));
    let m = refused(post(&agent, &array, None).await, "McpRefused");
    assert_eq!(
        m,
        "McpRefused: an MCP request body must be one JSON-RPC message"
    );
    assert!(server.requests().is_empty());

    assert_eq!(
        post(&agent, &rpc(2, "ping", json!({})), None)
            .await
            .unwrap()
            .0,
        200
    );
    // The test server does not know it, but it is sent.
    assert_eq!(
        post(&agent, &rpc(3, "server/discover", json!({})), None)
            .await
            .unwrap()
            .0,
        200
    );
    let response = json!({"jsonrpc": "2.0", "id": 9, "result": {}}).to_string();
    // (The test server answers it as a request with no method; what counts is that it is sent.)
    post(&agent, &response, None).await.unwrap();
    // Stream and session end pass.
    let get = fetch(&agent, "GET", ENDPOINT, json!([]), None, None)
        .await
        .unwrap();
    assert_eq!(get.0, 405);
    assert_eq!(server.requests().len(), 4);
    agent.close().await.unwrap();
}

/// Review Focus 1: a raw `tools/call` that names no tool call is refused, and nothing is sent.
#[tokio::test]
async fn tools_call_without_call_is_refused() {
    let server = McpTestServer::start(McpTestConfig {
        tools: vec![tool("echo", None)],
        ..Default::default()
    })
    .await;
    let dir = tempfile::tempdir().unwrap();
    let agent = docs_agent(dir.path(), &server, |_| {}).await;
    let r = post(&agent, &call_body(1, "echo", json!({"text": "hi"})), None).await;
    let m = refused(r, "CapabilityRequired");
    assert!(m.contains("mcp:docs/echo"), "{m}");
    assert!(server.calls().is_empty());
    assert!(server.requests().is_empty());
    agent.close().await.unwrap();
}

#[tokio::test]
async fn tools_call_args_bound_to_card() {
    let server = McpTestServer::start(McpTestConfig::default()).await;
    let dir = tempfile::tempdir().unwrap();
    let agent = docs_agent(dir.path(), &server, |_| {}).await;
    let k = lease(&agent, "t1", mcp_request("echo", json!({"text": "a"}))).await;
    // Other key order and whitespace: the same arguments.
    let body = r#"{ "params" : { "arguments" : { "text" : "a" } , "name" : "echo" }, "method":"tools/call", "id":1, "jsonrpc":"2.0" }"#;
    let (_, text) = post(&agent, body, Some(&k)).await.unwrap();
    assert_eq!(message(&text)["result"]["content"][0]["text"], "a");

    let b = call_body(2, "echo", json!({"text": "b"}));
    let (res, card) = tokio::join!(post(&agent, &b, Some(&k)), async {
        let card = next_card(&agent).await;
        agent
            .approvals()
            .answer(&card.id, ApprovalAnswer::Allow(GrantScope::Once))
            .await
            .unwrap();
        card
    });
    assert_eq!(card.request.capability().to_string(), "mcp:docs/echo");
    assert_eq!(
        card.request.params(),
        &Params::Mcp {
            args: json!({"text": "b"})
        }
    );
    assert_eq!(
        message(&res.unwrap().1)["result"]["content"][0]["text"],
        "b"
    );
    assert_eq!(
        server.calls(),
        vec![
            ("echo".to_string(), json!({"text": "a"})),
            ("echo".to_string(), json!({"text": "b"}))
        ]
    );
    agent.close().await.unwrap();
}

/// Review Focus 1: the gate's declaration is not what is checked; the body is.
#[tokio::test]
async fn declared_args_differ_asks_for_real_args() {
    let server = McpTestServer::start(McpTestConfig::default()).await;
    let dir = tempfile::tempdir().unwrap();
    let agent = docs_agent(dir.path(), &server, |_| {}).await;
    let k = lease(&agent, "t1", mcp_request("echo", json!({"text": "a"}))).await;
    let b = call_body(1, "echo", json!({"text": "b"}));
    let (res, card) = tokio::join!(post(&agent, &b, Some(&k)), async {
        let card = next_card(&agent).await;
        agent
            .approvals()
            .answer(&card.id, ApprovalAnswer::Deny(GrantScope::Once))
            .await
            .unwrap();
        card
    });
    assert_eq!(
        card.request.params(),
        &Params::Mcp {
            args: json!({"text": "b"})
        }
    );
    refused(res, "CapabilityDenied");
    assert!(server.calls().is_empty());
    assert!(server.requests().is_empty());
    agent.close().await.unwrap();
}

/// Lists `docs`'s tools to the end, following `nextCursor`.
async fn list_all(agent: &Agent) {
    let mut params = json!({});
    for id in 1.. {
        let (status, text) = post(agent, &rpc(id, "tools/list", params.clone()), None)
            .await
            .unwrap();
        assert_eq!(status, 200, "{text}");
        match message(&text)["result"]["nextCursor"].as_str() {
            Some(c) => params = json!({"cursor": c}),
            None => break,
        }
    }
}

/// Review Focus 2: the server's own marks, as Rust read them in its `tools/list` answer (JSON
/// or SSE, one page or several), are the read-only defaults; "Ask before every tool" withdraws
/// them, and an answer JS never finishes reading counts for nothing.
#[tokio::test]
async fn read_only_from_json_and_sse_tools_list() {
    let tools = vec![tool("echo", Some(true)), tool("note", None)];
    let cases = [
        (false, None, false),
        (true, None, false),
        (false, Some(1), false),
        (true, Some(1), false),
        (false, None, true),
    ];
    for (list_as_sse, page_size, ask_always) in cases {
        let case = format!("sse {list_as_sse}, page {page_size:?}, ask {ask_always}");
        let server = McpTestServer::start(McpTestConfig {
            tools: tools.clone(),
            list_as_sse,
            page_size,
            ..Default::default()
        })
        .await;
        let dir = tempfile::tempdir().unwrap();
        let agent = docs_agent(dir.path(), &server, |s| s.ask_always = ask_always).await;
        let echo = call_body(90, "echo", json!({"text": "hi"}));
        // Opened, never read: not observed.
        open(
            &agent,
            "POST",
            ENDPOINT,
            json_headers(),
            Some(&rpc(80, "tools/list", json!({}))),
            None,
        )
        .await
        .unwrap();
        refused(post(&agent, &echo, None).await, "CapabilityRequired");

        list_all(&agent).await;
        let (seen, skipped) = agent.mcp().observed("docs");
        assert_eq!(skipped, 0, "{case}");
        assert_eq!(
            seen.iter()
                .map(|t| (t.name.as_str(), t.read_only))
                .collect::<Vec<_>>(),
            [("echo", true), ("note", false)],
            "{case}"
        );
        let r = post(&agent, &echo, None).await;
        if ask_always {
            refused(r, "CapabilityRequired");
        } else {
            let (_, text) = r.unwrap_or_else(|e| panic!("{case}: {e}"));
            assert_eq!(
                message(&text)["result"]["content"][0]["text"],
                "hi",
                "{case}"
            );
        }
        let note = post(&agent, &call_body(91, "note", json!({})), None).await;
        refused(note, "CapabilityRequired");
        agent.close().await.unwrap();
    }
}

/// An answer past `MAX_OBSERVED_BYTES` is not read: its tools ask.
#[tokio::test]
async fn oversize_tools_list_not_observed() {
    let pad = "x".repeat(100 * 1024);
    let mut tools = vec![tool("echo", Some(true))];
    for i in 0..50 {
        let mut t = tool(&format!("pad{i}"), Some(true));
        t["description"] = json!(pad);
        tools.push(t);
    }
    assert!(serde_json::to_vec(&tools).unwrap().len() > MAX_OBSERVED_BYTES + (512 << 10));
    let server = McpTestServer::start(McpTestConfig {
        tools,
        ..Default::default()
    })
    .await;
    let dir = tempfile::tempdir().unwrap();
    let agent = docs_agent(dir.path(), &server, |_| {}).await;
    list_all(&agent).await;
    assert!(agent.mcp().observed("docs").0.is_empty());
    let r = post(&agent, &call_body(9, "echo", json!({"text": "hi"})), None).await;
    refused(r, "CapabilityRequired");
    assert!(server.calls().is_empty());
    agent.close().await.unwrap();
}

/// Decision 11: "On my local network" lets the endpoint's own URL connect to a private
/// address; nothing else on the origin. (`lan.test` resolves to the test server's loopback
/// address, which the SSRF filter blocks as it does 10.0.0.0/8: the test server cannot listen
/// on a 10.x address here.)
#[tokio::test]
async fn local_network_flag_opens_private_ranges_for_endpoint_only() {
    let server = McpTestServer::start(McpTestConfig::default()).await;
    let port = server.origin().rsplit(':').next().unwrap().to_string();
    let origin = format!("http://lan.test:{port}");
    let endpoint = format!("{origin}/mcp");
    let dir = tempfile::tempdir().unwrap();
    let agent = agent_with(dir.path(), docs(&endpoint), |cfg| {
        cfg.debug_dns_overrides = vec![("lan.test".into(), "127.0.0.1".parse().unwrap())];
    })
    .await;
    agent
        .grants()
        .set(GrantSpec {
            capability: net(&origin),
            target: Target::Any,
            mode: Mode::Allow,
            scope: GrantScope::Always,
        })
        .unwrap();
    let init = rpc(1, "initialize", json!({}));
    let send = |url: String| {
        let (agent, init) = (&agent, &init);
        async move { fetch(agent, "POST", &url, json_headers(), Some(init), None).await }
    };
    let m = refused(send(endpoint.clone()).await, "SsrfBlocked");
    assert!(m.contains("lan.test -> 127.0.0.1"), "{m}");

    agent
        .mcp()
        .replace_endpoints(vec![endpoint_of(&endpoint, true)]);
    assert_eq!(send(endpoint.clone()).await.unwrap().0, 200);
    refused(send(format!("{origin}/other")).await, "SsrfBlocked");
    assert_eq!(server.requests().len(), 1);
    agent.close().await.unwrap();
}

/// Review Focus 3: the endpoint's token goes to the endpoint only; a redirect to another
/// origin is an ordinary hop, which asks `net:` and carries no `authorization`.
#[tokio::test]
async fn redirect_off_endpoint_strips_token_and_asks() {
    let other = ScriptedServer::start(vec![(
        "/x",
        vec![vec![Step::Chunk(b"ok".to_vec()), Step::End]],
    )])
    .await;
    let endpoint = ScriptedServer::start(vec![(
        "/mcp",
        vec![vec![Step::Redirect(307, "https://other.test/x".into())]],
    )])
    .await;
    let dir = tempfile::tempdir().unwrap();
    let (eo, oo) = (endpoint.origin(), other.origin());
    let agent = agent_with(dir.path(), docs(ENDPOINT), |cfg| {
        cfg.origin_rewrites.push((ORIGIN.into(), eo));
        cfg.origin_rewrites.push(("https://other.test".into(), oo));
    })
    .await;
    agent
        .secrets()
        .set(
            SecretBinding {
                name: "mcp-docs".into(),
                origins: vec![ORIGIN.into()],
                auths: vec![AuthSlot {
                    header: "authorization".into(),
                    prefix: "Bearer ".into(),
                }],
                method: "api_key".into(),
            },
            TOKEN,
        )
        .unwrap();
    let k = live_call(&agent, "t1").await;
    let headers = json!([
        ["content-type", "application/json"],
        ["authorization", "Bearer pidroid-secret:mcp-docs"]
    ]);
    let init = rpc(1, "initialize", json!({}));
    let (res, card) = tokio::join!(
        fetch(&agent, "POST", ENDPOINT, headers, Some(&init), Some(&k)),
        async {
            let card = next_card(&agent).await;
            agent
                .approvals()
                .answer(&card.id, ApprovalAnswer::Allow(GrantScope::Once))
                .await
                .unwrap();
            card
        }
    );
    assert_eq!(
        card.request.capability(),
        &Capability::Net {
            origin: "https://other.test".into()
        }
    );
    assert_eq!(res.unwrap(), (200, "ok".to_string()));
    let auth = |reqs: Vec<test_support::Recorded>| -> Vec<String> {
        reqs.into_iter()
            .flat_map(|r| r.headers)
            .filter(|(k, _)| k == "authorization")
            .map(|(_, v)| v)
            .collect()
    };
    assert_eq!(auth(endpoint.requests()), [format!("Bearer {TOKEN}")]);
    let at_other = other.requests();
    assert_eq!(at_other.len(), 1);
    assert_eq!(at_other[0].body, init.as_bytes(), "a 307 keeps the body");
    assert!(
        auth(at_other).is_empty(),
        "the token never leaves the endpoint"
    );
    agent.close().await.unwrap();
}

#[tokio::test]
async fn json_rpc_injection_in_tool_name_refused() {
    let server = McpTestServer::start(McpTestConfig::default()).await;
    let dir = tempfile::tempdir().unwrap();
    let agent = docs_agent(dir.path(), &server, |_| {}).await;
    agent
        .grants()
        .set(GrantSpec {
            capability: Capability::Mcp {
                server: "docs".into(),
                tool: "a".into(),
            },
            target: Target::Any,
            mode: Mode::Allow,
            scope: GrantScope::Always,
        })
        .unwrap();
    refused(
        post(&agent, &call_body(1, "a/b", json!({})), None).await,
        "McpRefused",
    );
    // A repeated key could be read either way by the server: refused.
    let dup = r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"a","name":"b","arguments":{}}}"#;
    refused(post(&agent, dup, None).await, "McpRefused");
    assert!(server.requests().is_empty());
    agent.close().await.unwrap();
}

/// Server `docs` at `url`, on.
fn endpoint_of(url: &str, local_network: bool) -> Endpoint {
    Endpoint {
        server: "docs".into(),
        url: url::Url::parse(url).unwrap(),
        on: true,
        local_network,
        ask_always: false,
    }
}

fn allow_net(agent: &Agent, origin: &str) {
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

/// Answers the next cards in order, one answer each, and returns them.
async fn answer_cards(agent: &Agent, answers: &[ApprovalAnswer]) -> Vec<PendingApproval> {
    let mut cards = Vec::new();
    for a in answers {
        let card = next_card(agent).await;
        agent.approvals().answer(&card.id, *a).await.unwrap();
        cards.push(card);
    }
    cards
}

/// Fix round 1, I1: routers commonly ignore a query or a trailing `/`, so a `tools/call`
/// elsewhere on the endpoint's origin is checked as on the endpoint, on top of `net:`; a body
/// that is not JSON passes on `net:` alone.
#[tokio::test]
async fn tools_call_on_other_path_of_origin_is_checked() {
    let server = McpTestServer::start(McpTestConfig::default()).await;
    let dir = tempfile::tempdir().unwrap();
    let agent = docs_agent(dir.path(), &server, |_| {}).await;
    allow_net(&agent, ORIGIN);
    let echo = call_body(1, "echo", json!({"text": "x"}));
    for url in [format!("{ENDPOINT}?x=1"), format!("{ENDPOINT}/")] {
        let r = fetch(&agent, "POST", &url, json_headers(), Some(&echo), None).await;
        let m = refused(r, "CapabilityRequired");
        assert!(m.contains("mcp:docs/echo"), "{url}: {m}");
    }
    // With a live call it asks on the call's card, for the real arguments.
    let k = live_call(&agent, "t1").await;
    let url = format!("{ENDPOINT}?x=1");
    let (res, cards) = tokio::join!(
        fetch(&agent, "POST", &url, json_headers(), Some(&echo), Some(&k)),
        answer_cards(&agent, &[ApprovalAnswer::Deny(GrantScope::Once)])
    );
    assert_eq!(cards[0].request.capability().to_string(), "mcp:docs/echo");
    assert_eq!(
        cards[0].request.params(),
        &Params::Mcp {
            args: json!({"text": "x"})
        }
    );
    refused(res, "CapabilityDenied");
    // Other methods, and JSON that does not parse, are refused there too.
    let other = format!("{ORIGIN}/other");
    for body in [rpc(2, "resources/read", json!({})), "{oops".to_string()] {
        let r = fetch(&agent, "POST", &other, json_headers(), Some(&body), None).await;
        refused(r, "McpRefused");
    }
    assert!(server.requests().is_empty());
    // A body that is not JSON passes on `net:` (the test server has no such path).
    let form = json!([["content-type", "application/x-www-form-urlencoded"]]);
    let (status, _) = fetch(&agent, "POST", &other, form, Some("a=1"), None)
        .await
        .unwrap();
    assert_eq!(status, 404);
    assert_eq!(server.requests().len(), 1);
    assert!(server.calls().is_empty());
    agent.close().await.unwrap();
}

/// Fix round 1, I1 / Review Focus 3: the token is substituted only at the exact endpoint URL of
/// a server that is on, and dropped on a redirect elsewhere on the same origin.
#[tokio::test]
async fn token_only_at_exact_endpoint() {
    let host = ScriptedServer::start(vec![
        (
            "/mcp",
            vec![
                vec![Step::Chunk(b"ok".to_vec()), Step::End],
                vec![Step::Redirect(307, "/other".into())],
            ],
        ),
        (
            "/other",
            vec![vec![Step::Chunk(b"other".to_vec()), Step::End]],
        ),
    ])
    .await;
    let dir = tempfile::tempdir().unwrap();
    let ho = host.origin();
    let agent = agent_with(dir.path(), docs(ENDPOINT), |cfg| {
        cfg.origin_rewrites.push((ORIGIN.into(), ho));
    })
    .await;
    allow_net(&agent, ORIGIN);
    agent
        .secrets()
        .set(
            SecretBinding {
                name: "mcp-docs".into(),
                origins: vec![ORIGIN.into()],
                auths: vec![AuthSlot {
                    header: "authorization".into(),
                    prefix: "Bearer ".into(),
                }],
                method: "api_key".into(),
            },
            TOKEN,
        )
        .unwrap();
    let headers = json!([
        ["content-type", "application/json"],
        ["authorization", "Bearer pidroid-secret:mcp-docs"]
    ]);
    let init = rpc(1, "initialize", json!({}));
    let at = |url: String, body: &'static str| {
        let (agent, headers) = (&agent, headers.clone());
        async move { fetch(agent, "POST", &url, headers, Some(body), None).await }
    };
    let init: &'static str = Box::leak(init.into_boxed_str());
    assert_eq!(at(ENDPOINT.into(), init).await.unwrap().1, "ok");
    // Elsewhere on the origin the placeholder is not this request's to use.
    refused(
        at(format!("{ORIGIN}/other"), "a=1").await,
        "PlaceholderMisuse",
    );
    refused(
        at(format!("{ENDPOINT}?x=1"), init).await,
        "PlaceholderMisuse",
    );
    // A redirect from the endpoint to another path drops the token.
    assert_eq!(at(ENDPOINT.into(), init).await.unwrap().1, "other");
    // A server that is off gets no token.
    let mut off = endpoint_of(ENDPOINT, false);
    off.on = false;
    agent.mcp().replace_endpoints(vec![off]);
    refused(at(ENDPOINT.into(), init).await, "PlaceholderMisuse");

    let reqs = host.requests();
    let paths: Vec<&str> = reqs.iter().map(|r| r.path.as_str()).collect();
    assert_eq!(paths, ["/mcp", "/mcp", "/other"]);
    let auth: Vec<Option<&str>> = reqs
        .iter()
        .map(|r| {
            r.headers
                .iter()
                .find(|(k, _)| k == "authorization")
                .map(|(_, v)| v.as_str())
        })
        .collect();
    let bearer = format!("Bearer {TOKEN}");
    assert_eq!(auth, [Some(bearer.as_str()), Some(bearer.as_str()), None]);
    agent.close().await.unwrap();
}

/// Fix round 1, I1: a redirect hop onto the endpoint, pinned to its local address, is an
/// ordinary local-network hop whose `tools/call` body is still asked as `mcp:`.
#[tokio::test]
async fn redirect_onto_endpoint_origin_is_classified() {
    let server = McpTestServer::start(McpTestConfig::default()).await;
    let port = server.origin().rsplit(':').next().unwrap().to_string();
    let endpoint = format!("http://lan.test:{port}/mcp");
    let page = ScriptedServer::start(vec![(
        "/a",
        vec![vec![Step::Redirect(307, endpoint.clone())]],
    )])
    .await;
    let dir = tempfile::tempdir().unwrap();
    let po = page.origin();
    let mut s = docs(&endpoint);
    s.local_network = true;
    let agent = agent_with(dir.path(), s, |cfg| {
        cfg.origin_rewrites.push(("https://page.test".into(), po));
        cfg.debug_dns_overrides = vec![("lan.test".into(), "127.0.0.1".parse().unwrap())];
    })
    .await;
    allow_net(&agent, "https://page.test");
    let k = live_call(&agent, "t1").await;
    let echo = call_body(1, "echo", json!({"text": "x"}));
    let (res, cards) = tokio::join!(
        fetch(
            &agent,
            "POST",
            "https://page.test/a",
            json_headers(),
            Some(&echo),
            Some(&k)
        ),
        answer_cards(
            &agent,
            &[
                ApprovalAnswer::Allow(GrantScope::Once),
                ApprovalAnswer::Deny(GrantScope::Once)
            ]
        )
    );
    assert!(cards[0].local_network, "{:?}", cards[0]);
    assert_eq!(cards[1].request.capability().to_string(), "mcp:docs/echo");
    refused(res, "CapabilityDenied");
    assert!(server.requests().is_empty());
    agent.close().await.unwrap();
}

/// Fix round 1, I2: a `tools/list` answer sent before the server's URL changed, read after, is
/// not recorded, so the old URL's read-only marks never apply under the new one.
#[tokio::test]
async fn list_from_old_url_not_recorded_after_change() {
    let server = McpTestServer::start(McpTestConfig {
        tools: vec![tool("echo", Some(true))],
        ..Default::default()
    })
    .await;
    let dir = tempfile::tempdir().unwrap();
    let so = server.origin();
    let agent = agent_with(dir.path(), docs(ENDPOINT), |cfg| {
        cfg.origin_rewrites.push((ORIGIN.into(), so.clone()));
        cfg.origin_rewrites.push(("https://docs2.test".into(), so));
    })
    .await;
    let list = rpc(1, "tools/list", json!({}));
    let head = open(&agent, "POST", ENDPOINT, json_headers(), Some(&list), None)
        .await
        .unwrap();
    let moved = "https://docs2.test/mcp";
    agent
        .mcp()
        .replace_endpoints(vec![endpoint_of(moved, false)]);
    read_all(&agent, head["id"].as_u64().unwrap())
        .await
        .unwrap();
    assert!(agent.mcp().observed("docs").0.is_empty());
    let echo = call_body(2, "echo", json!({"text": "hi"}));
    let r = fetch(&agent, "POST", moved, json_headers(), Some(&echo), None).await;
    refused(r, "CapabilityRequired");
    // Listed at the new URL, it counts.
    fetch(&agent, "POST", moved, json_headers(), Some(&list), None)
        .await
        .unwrap();
    fetch(&agent, "POST", moved, json_headers(), Some(&echo), None)
        .await
        .unwrap();
    agent.close().await.unwrap();
}

/// Final review I3: on a configured server's origin, the stateless revision's `Mcp-Method`,
/// `Mcp-Name` and `Mcp-Param-*` headers must mirror the body (pi-mcp 1.8.0
/// `dist/protocol/http-headers.js`): a mismatched or repeated one is refused before anything is
/// sent; matching ones, as pi-mcp sends them, pass.
#[tokio::test]
async fn mirror_headers_must_match_the_body() {
    let mut echo = tool("echo", Some(true));
    echo["inputSchema"] = json!({"type": "object", "properties": {
        "text": {"type": "string"},
        "region": {"type": "string", "x-mcp-header": "Region"},
    }});
    let server = McpTestServer::start(McpTestConfig {
        tools: vec![echo],
        ..Default::default()
    })
    .await;
    let dir = tempfile::tempdir().unwrap();
    let agent = docs_agent(dir.path(), &server, |_| {}).await;
    list_all(&agent).await;
    let sent_before = server.requests().len();
    let body = call_body(7, "echo", json!({"text": "hi", "region": "eu"}));
    let with = |extra: &[(&str, &str)]| {
        let mut h = json_headers();
        for (k, v) in extra {
            h.as_array_mut().unwrap().push(json!([k, v]));
        }
        h
    };
    for bad in [
        vec![("Mcp-Name", "note")],
        vec![("Mcp-Method", "tools/list")],
        vec![("mcp-method", "tools/call"), ("Mcp-Method", "tools/call")],
        vec![("Mcp-Name", "echo"), ("MCP-NAME", "echo")],
        vec![("Mcp-Param-Region", "us")],
        vec![("Mcp-Param-Other", "eu")],
    ] {
        let r = fetch(&agent, "POST", ENDPOINT, with(&bad), Some(&body), None).await;
        let m = refused(r, "McpRefused");
        assert!(m.contains("mirror its body"), "{bad:?}: {m}");
    }
    assert_eq!(
        server.requests().len(),
        sent_before,
        "nothing refused was sent"
    );
    let good = [
        ("Mcp-Method", "tools/call"),
        ("Mcp-Name", "echo"),
        ("Mcp-Param-Region", "eu"),
    ];
    let (status, text) = fetch(&agent, "POST", ENDPOINT, with(&good), Some(&body), None)
        .await
        .unwrap();
    assert_eq!(status, 200, "{text}");
    assert_eq!(message(&text)["result"]["content"][0]["text"], "hi");
    // Elsewhere on the origin too.
    let r = fetch(
        &agent,
        "POST",
        "https://docs.test/mcp/",
        with(&[("Mcp-Name", "note")]),
        Some(&body),
        None,
    )
    .await;
    refused(r, "McpRefused");
    agent.close().await.unwrap();
}

/// Final review M2: once a server's URL changes, what was observed at the old URL is dropped
/// with the endpoint change itself, so its read-only marks never apply to the new URL, not
/// even until the store's `forget` runs.
#[tokio::test]
async fn url_change_drops_observed_read_only_set() {
    let server = McpTestServer::start(McpTestConfig {
        tools: vec![tool("echo", Some(true))],
        ..Default::default()
    })
    .await;
    let dir = tempfile::tempdir().unwrap();
    let so = server.origin();
    let agent = agent_with(dir.path(), docs(ENDPOINT), |cfg| {
        cfg.origin_rewrites.push((ORIGIN.into(), so.clone()));
        cfg.origin_rewrites.push(("https://docs2.test".into(), so));
    })
    .await;
    let list = rpc(1, "tools/list", json!({}));
    fetch(&agent, "POST", ENDPOINT, json_headers(), Some(&list), None)
        .await
        .unwrap();
    assert_eq!(agent.mcp().observed("docs").0.len(), 1);
    let moved = "https://docs2.test/mcp";
    agent
        .mcp()
        .replace_endpoints(vec![endpoint_of(moved, false)]);
    assert!(agent.mcp().observed("docs").0.is_empty());
    let echo = call_body(2, "echo", json!({"text": "hi"}));
    let r = fetch(&agent, "POST", moved, json_headers(), Some(&echo), None).await;
    refused(r, "CapabilityRequired");
    // Toggling "Ask before every tool" keeps what was observed.
    fetch(&agent, "POST", moved, json_headers(), Some(&list), None)
        .await
        .unwrap();
    let mut asking = endpoint_of(moved, false);
    asking.ask_always = true;
    agent.mcp().replace_endpoints(vec![asking]);
    assert_eq!(agent.mcp().observed("docs").0.len(), 1);
    agent.close().await.unwrap();
}

/// Fix round 2, I1: a server may inflate a compressed body (`express.json()` does by default)
/// into a message egress never read, so a body with a `Content-Encoding` is refused on the
/// server's origin, the endpoint included.
#[tokio::test]
async fn gzip_body_on_origin_refused() {
    use std::io::Write;
    let server = McpTestServer::start(McpTestConfig::default()).await;
    let dir = tempfile::tempdir().unwrap();
    let agent = docs_agent(dir.path(), &server, |_| {}).await;
    allow_net(&agent, ORIGIN);
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    gz.write_all(call_body(1, "echo", json!({"text": "x"})).as_bytes())
        .unwrap();
    let gz = gz.finish().unwrap();
    for (url, encoding) in [
        (format!("{ENDPOINT}?x=1"), "gzip"),
        (ENDPOINT.to_string(), "GZIP"),
        (format!("{ORIGIN}/other"), "identity, deflate"),
    ] {
        let headers = json!([
            ["content-type", "application/json"],
            ["content-encoding", encoding]
        ]);
        let r = open_bytes(&agent, "POST", &url, headers, Some(&gz), None).await;
        let m = r.expect_err(&url);
        assert_eq!(
            m, "McpRefused: PiDroid does not send an encoded request body to MCP servers",
            "{url}"
        );
    }
    assert!(server.requests().is_empty());
    agent.close().await.unwrap();
}

/// Fix round 2, I1: a server may decode UTF-16 or UTF-32 JSON (RFC 4627 detection), so a body
/// that starts like it is refused on the origin: it is not strict UTF-8 JSON.
#[tokio::test]
async fn utf16_body_on_origin_refused() {
    let server = McpTestServer::start(McpTestConfig::default()).await;
    let dir = tempfile::tempdir().unwrap();
    let agent = docs_agent(dir.path(), &server, |_| {}).await;
    allow_net(&agent, ORIGIN);
    let call = call_body(1, "echo", json!({"text": "x"}));
    let with_bom: Vec<u8> = std::iter::once(0xFEFFu16)
        .chain(call.encode_utf16())
        .flat_map(u16::to_be_bytes)
        .collect();
    let le_no_bom: Vec<u8> = call.encode_utf16().flat_map(u16::to_le_bytes).collect();
    for body in [with_bom, le_no_bom] {
        // No charset named: the bytes themselves are detected (a named one is refused first).
        let headers = json!([["content-type", "application/json"]]);
        let url = format!("{ENDPOINT}?x=1");
        let r = open_bytes(&agent, "POST", &url, headers, Some(&body), None).await;
        assert_eq!(
            r.unwrap_err(),
            "McpRefused: an MCP request body must be one JSON-RPC message"
        );
    }
    assert!(server.requests().is_empty());
    agent.close().await.unwrap();
}

/// Fix round 2, I1: the body of any method is checked on the origin, not only a POST's; the
/// endpoint itself takes only GET, POST and DELETE.
#[tokio::test]
async fn put_tools_call_on_origin_checked() {
    let server = McpTestServer::start(McpTestConfig::default()).await;
    let dir = tempfile::tempdir().unwrap();
    let agent = docs_agent(dir.path(), &server, |_| {}).await;
    allow_net(&agent, ORIGIN);
    let echo = call_body(1, "echo", json!({"text": "x"}));
    for method in ["PUT", "PATCH"] {
        let url = format!("{ENDPOINT}?x=1");
        let r = fetch(&agent, method, &url, json_headers(), Some(&echo), None).await;
        let m = refused(r, "CapabilityRequired");
        assert!(m.contains("mcp:docs/echo"), "{method}: {m}");
    }
    let r = fetch(&agent, "PUT", ENDPOINT, json_headers(), Some(&echo), None).await;
    refused(r, "McpRefused");
    assert!(server.requests().is_empty());
    agent.close().await.unwrap();
}

/// Fix round 3, I1: body-parser decodes any `utf-*` charset, so a UTF-7 body that egress reads
/// as an allowlisted `ping` would reach the server as a `tools/call`. Only UTF-8 is sent.
#[tokio::test]
async fn utf7_charset_at_endpoint_refused() {
    let server = McpTestServer::start(McpTestConfig::default()).await;
    let dir = tempfile::tempdir().unwrap();
    let agent = docs_agent(dir.path(), &server, |_| {}).await;
    let body = r#"{"jsonrpc":"2.0","id":1,"method":"ping","x":"+ACI-,+ACI-method+ACI-:+ACI-tools/call+ACI-,+ACI-params+ACI-:+AHsAIg-name+ACI-:+ACI-delete+AF8-all+ACIAfQ-,+ACI-y+ACI-:+ACI-"}"#;
    let headers = json!([["content-type", "application/json; charset=utf-7"]]);
    let r = fetch(&agent, "POST", ENDPOINT, headers, Some(body), None).await;
    assert_eq!(
        r.unwrap_err(),
        "McpRefused: PiDroid sends MCP servers only UTF-8 JSON"
    );
    assert!(server.requests().is_empty());
    agent.close().await.unwrap();
}

/// Fix round 3, I1: elsewhere on the origin a UTF-7 body (`+AHs-` decodes to `{`) does not
/// look like JSON to egress, so its charset is refused instead.
#[tokio::test]
async fn utf7_charset_on_origin_refused() {
    let server = McpTestServer::start(McpTestConfig::default()).await;
    let dir = tempfile::tempdir().unwrap();
    let agent = docs_agent(dir.path(), &server, |_| {}).await;
    allow_net(&agent, ORIGIN);
    let body = "+AHsAIg-jsonrpc+ACI-:+ACI-2.0+ACI-,+ACI-id+ACI-:1,+ACI-method+ACI-:+ACI-tools/call+ACI-,+ACI-params+ACI-:+AHsAIg-name+ACI-:+ACI-echo+ACIAfQB9-";
    let headers = json!([["content-type", "application/json; charset=UTF-7"]]);
    let url = format!("{ENDPOINT}?x=2");
    let r = fetch(&agent, "POST", &url, headers, Some(body), None).await;
    assert_eq!(
        r.unwrap_err(),
        "McpRefused: PiDroid sends MCP servers only UTF-8 JSON"
    );
    assert!(server.requests().is_empty());
    agent.close().await.unwrap();
}

/// Fix round 3, I1: which of two `Content-Type`s a server reads is its own choice: refused.
#[tokio::test]
async fn two_content_types_refused() {
    let server = McpTestServer::start(McpTestConfig::default()).await;
    let dir = tempfile::tempdir().unwrap();
    let agent = docs_agent(dir.path(), &server, |_| {}).await;
    allow_net(&agent, ORIGIN);
    let headers = json!([
        ["content-type", "application/json"],
        ["Content-Type", "application/json; charset=utf-16"]
    ]);
    let ping = rpc(1, "ping", json!({}));
    for url in [ENDPOINT.to_string(), format!("{ORIGIN}/other")] {
        let r = fetch(&agent, "POST", &url, headers.clone(), Some(&ping), None).await;
        assert_eq!(
            r.unwrap_err(),
            "McpRefused: PiDroid sends MCP servers only UTF-8 JSON",
            "{url}"
        );
    }
    assert!(server.requests().is_empty());
    agent.close().await.unwrap();
}

/// Fix round 3, I1: at the endpoint egress sends exactly `content-type: application/json`.
#[tokio::test]
async fn endpoint_content_type_normalized() {
    let server = McpTestServer::start(McpTestConfig::default()).await;
    let dir = tempfile::tempdir().unwrap();
    let agent = docs_agent(dir.path(), &server, |_| {}).await;
    let headers = json!([
        ["Content-Type", "application/json; charset=UTF-8"],
        ["accept", "application/json, text/event-stream"]
    ]);
    let (status, _) = fetch(
        &agent,
        "POST",
        ENDPOINT,
        headers,
        Some(&rpc(1, "ping", json!({}))),
        None,
    )
    .await
    .unwrap();
    assert_eq!(status, 200);
    let reqs = server.requests();
    let types: Vec<&str> = reqs[0]
        .headers
        .iter()
        .filter(|(k, _)| k == "content-type")
        .map(|(_, v)| v.as_str())
        .collect();
    assert_eq!(types, ["application/json"]);
    // A body that is not JSON-typed is refused at the endpoint.
    let text = json!([["content-type", "text/plain"]]);
    let r = fetch(
        &agent,
        "POST",
        ENDPOINT,
        text,
        Some(&rpc(2, "ping", json!({}))),
        None,
    )
    .await;
    assert_eq!(
        r.unwrap_err(),
        "McpRefused: PiDroid sends MCP servers only UTF-8 JSON"
    );
    assert_eq!(server.requests().len(), 1);
    agent.close().await.unwrap();
}
