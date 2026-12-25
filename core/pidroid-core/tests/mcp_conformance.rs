//! pi-mcp 1.8.0 on QuickJS (plan 2e Task 1): the conformance bundle's `mcpProbe` connects `McpClient` over
//! `StreamableHttpTransport` to a `McpTestServer`, through the runtime's egress `fetch`.

use crate::common;

use common::test_config;
use pidroid_core::agent::Agent;
use pidroid_core::broker::capability::Mode;
use pidroid_core::broker::GrantKind;
use pidroid_core::broker::{GrantScope, GrantSpec};
use pidroid_core::mcp::{McpServer, McpStore};
use serde_json::{json, Value};
use test_support::{McpTestConfig, McpTestServer};

const BUNDLE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../runtime-js/dist/conformance.mjs"
);

/// No request reaches it; these agents never make a model call.
const NO_SERVER: &str = "http://127.0.0.1:9";

/// `createMcpToolName("s", "t".repeat(80))` as Node computes it from pi-mcp 1.8.0 (`naming.js` L15–21): 64 characters,
/// the cut name and `_` and the first 8 hex digits of the sha256 of the full name.
const NODE_LONG_NAME: &str = "mcp__s__ttttttttttttttttttttttttttttttttttttttttttttttt_02174516";

fn tool(name: &str) -> Value {
    json!({"name": name, "description": name, "inputSchema": {"type": "object"}})
}

/// Server `s`'s endpoint, rewritten to the test server: no `net:` grant is needed (the endpoint rule, Task 4).
const ENDPOINT: &str = "https://mcp.test/mcp";

/// An agent with the conformance bundle loaded, `s` configured at [`ENDPOINT`] (the test server at `origin`) and its
/// `echo` allowed (the probe's fetches name no tool call, so a call that asks would be refused).
async fn agent_for(origin: &str) -> (tempfile::TempDir, Agent) {
    let dir = tempfile::tempdir().unwrap();
    McpStore::open(&dir.path().join("config"))
        .unwrap()
        .save(
            McpServer {
                name: "s".into(),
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
    let mut cfg = test_config(dir.path(), NO_SERVER);
    // The probe below is the only client: the `mcp-http` built-in's connection would add requests.
    cfg.debug_mcp_off = true;
    cfg.limits.cpu_slice = pidroid_core::conformance::CONFORMANCE_CPU_SLICE;
    cfg.origin_rewrites
        .push(("https://mcp.test".into(), origin.to_string()));
    let agent = Agent::start(cfg).await.unwrap();
    agent
        .grants()
        .set(GrantSpec {
            verb: pidroid_core::broker::path::Verb::Call,
            path: pidroid_core::broker::path::mcp("s", "echo").unwrap(),
            matching: pidroid_core::broker::path::Match::Prefix,
            kind: GrantKind::Plain,
            mode: Mode::Allow,
            scope: GrantScope::Always,
            conversation: None,
            label: None,
        })
        .unwrap();
    let source = std::fs::read_to_string(BUNDLE).unwrap_or_else(|e| {
        panic!("{BUNDLE}: {e}. Run `npm run build:conformance` in runtime-js first")
    });
    agent
        .debug_load_module("conformance", &source)
        .await
        .unwrap();
    (dir, agent)
}

async fn probe(agent: &Agent, url: &str) -> Value {
    let out = agent
        .debug_call("conformance", "mcpProbe", &json!([url]).to_string())
        .await
        .unwrap();
    serde_json::from_str(&out).unwrap()
}

/// The same server, answering `tools/list` as SSE and `tools/call` as JSON, then the reverse.
#[tokio::test]
async fn pi_mcp_json_and_sse_over_egress() {
    for (list_as_sse, call_as_sse) in [(true, false), (false, true)] {
        let server = McpTestServer::start(McpTestConfig {
            tools: vec![tool("echo"), tool("big")],
            list_as_sse,
            call_as_sse,
            session: true,
            ..Default::default()
        })
        .await;
        let (_dir, agent) = agent_for(&server.origin()).await;
        let got = probe(&agent, ENDPOINT).await;
        assert_eq!(got["error"], Value::Null, "{got}");
        assert_eq!(got["tools"], json!(["echo", "big"]), "{got}");
        assert_eq!(got["echo"], "hi", "{got}");
        assert_eq!(
            server.calls(),
            vec![("echo".to_string(), json!({"text": "hi"}))]
        );
        // The session id the server issued comes back on every later request.
        let reqs = server.requests();
        assert!(
            reqs.iter().skip(1).filter(|r| r.method == "POST").all(|r| r
                .headers
                .contains(&("mcp-session-id".into(), "test-session-1".into()))),
            "{reqs:?}"
        );
    }
}

/// `createMcpToolName` hashes a long name with `createHash("sha256")`: the shim gives Node's answer on QuickJS.
#[tokio::test]
async fn pi_mcp_long_name_hash_on_quickjs() {
    let server = McpTestServer::start(McpTestConfig {
        tools: vec![tool("echo")],
        ..Default::default()
    })
    .await;
    let (_dir, agent) = agent_for(&server.origin()).await;
    let got = probe(&agent, ENDPOINT).await;
    assert_eq!(got["longName"], NODE_LONG_NAME, "{got}");
}
