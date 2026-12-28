//! A provider's `toolOrigins` in the real runtime: an installed extension declares a keyed provider with a tool origin
//! (the shape of Tinfoil's web-search enclave), and its tool sends a tagged request there. The call asks the user once
//! on a `net:` card for exactly that request, the stored key goes out in the request's header, and nothing is metered as
//! a model request. The tool origin's server is a `ScriptedServer`, the origin rewritten to it; no key or network
//! beyond the loopback is used.

use crate::common;

use std::sync::Arc;
use std::time::Duration;

use common::{script, test_config, tool_call_sse, tool_results, within, TEST_KEY};
use pidroid_core::agent::{Agent, AgentConfig, AgentError, SubmitOutcome};
use pidroid_core::broker::{ApprovalAnswer, GrantScope};
use pidroid_core::datadir::DataDir;
use pidroid_core::egress::{AuthSlot, SecretBinding};
use pidroid_core::policy::PolicyStore;
use pidroid_core::secrets::SecretStore;
use serde_json::json;
use test_support::{ScriptedServer, Step};

const HELLO: &str = include_str!("fixtures/anthropic_hello.sse");
const MODEL_ORIGIN: &str = "https://model.test";
const TOOL_ORIGIN: &str = "https://tool.test";

/// Extension `toolext`: provider `ext-tool` (key to its model origin and its tool origin) and the tool `lookup`, which
/// POSTs to the tool origin as the provider, with its key's placeholder and the call's signal.
fn toolext() -> pidroid_core::ext::Snapshot {
    let source = format!(
        r#"import {{ defineTool }} from "@earendil-works/pi-durable";
import {{ definePiDroidExtension }} from "pidroid:extension";
import {{ envApiKeyAuth }} from "@earendil-works/pi-ai";
import {{ createProvider }} from "@earendil-works/pi-ai/models";
import {{ openAICompletionsApi }} from "@earendil-works/pi-ai/api/openai-completions.lazy";
import {{ obj }} from "@earendil-works/pi-schema";
import {{ providerFetch, providerKey }} from "pidroid:model";

const provider = createProvider({{
  id: "ext-tool", name: "Tool", baseUrl: "{MODEL_ORIGIN}/v1", auth: {{ apiKey: envApiKeyAuth("Tool", ["UNUSED_KEY"]) }},
  models: [{{ id: "m1", name: "M1", api: "openai-completions", provider: "ext-tool", baseUrl: "{MODEL_ORIGIN}/v1",
    reasoning: false, input: ["text"], cost: {{ input: 0, output: 0, cacheRead: 0, cacheWrite: 0 }}, contextWindow: 4096, maxTokens: 1024 }}],
  api: openAICompletionsApi(),
}});

const lookup = defineTool({{
  name: "lookup",
  description: "Ask the tool server.",
  parameters: obj({{}}),
  replay: "safe",
  execute: async (_args, _api, context) => {{
    const key = providerKey("ext-tool");
    if (key === undefined) return {{ output: [{{ type: "text", text: "no key" }}], isError: true }};
    const res = await providerFetch("ext-tool")("{TOOL_ORIGIN}/mcp", {{
      method: "POST",
      headers: {{ authorization: `Bearer ${{key}}`, "content-type": "application/json" }},
      body: "{{}}",
      signal: context.abortSignal,
    }});
    return {{ output: [{{ type: "text", text: await res.text() }}] }};
  }},
}});
export default definePiDroidExtension({{ name: "toolext", tools: [lookup], providers: [provider] }});
"#
    );
    let mut snap = common::inline("toolext", &source);
    let pkg = json!({
        "name": "toolext",
        "version": "1.0.0",
        "pidroid": {
            "extensions": ["./index.ts"],
            "test": "./test.ts",
            "capabilities": {
                "lookup": [{"verb": "call", "url": format!("{TOOL_ORIGIN}/mcp"), "method": "POST"}],
            },
            "providers": {
                "ext-tool": {
                    "name": "Tool",
                    "key": {
                        "origins": [MODEL_ORIGIN, TOOL_ORIGIN],
                        "header": "authorization",
                        "prefix": "Bearer ",
                    },
                    "origins": [{"origin": MODEL_ORIGIN}],
                    "toolOrigins": [TOOL_ORIGIN],
                },
            },
        },
    });
    snap.files
        .insert("package.json".into(), serde_json::to_vec(&pkg).unwrap());
    snap
}

fn binding() -> SecretBinding {
    SecretBinding {
        name: "provider-ext-tool".into(),
        origins: vec![MODEL_ORIGIN.into(), TOOL_ORIGIN.into()],
        auths: vec![AuthSlot {
            user: None,
            header: "authorization".into(),
            prefix: "Bearer ".into(),
        }],
        method: "api_key".into(),
    }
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

/// The tool server answers `pong`.
async fn tool_server() -> ScriptedServer {
    ScriptedServer::start(vec![(
        "/mcp",
        vec![
            vec![
                Step::Header("content-type", "text/plain".to_string()),
                Step::Chunk(b"pong".to_vec()),
                Step::End,
            ],
            vec![
                Step::Header("content-type", "text/plain".to_string()),
                Step::Chunk(b"pong".to_vec()),
                Step::End,
            ],
        ],
    )])
    .await
}

async fn agent_with_tool(dir: &std::path::Path, tools: &ScriptedServer, calls: usize) -> Agent {
    let scripts = (0..calls)
        .flat_map(|_| [script(&tool_call_sse("lookup", &json!({}))), script(HELLO)])
        .collect();
    let model = ScriptedServer::start(vec![("/v1/messages", scripts)]).await;
    common::install(dir, &[toolext()]);
    let mut cfg = test_config(dir, &model.origin());
    cfg.origin_rewrites
        .push((TOOL_ORIGIN.into(), tools.origin()));
    // The key is stored before the start, so the runtime's first provider list carries its placeholder.
    let data = Arc::new(DataDir::open(dir.to_path_buf()).unwrap());
    let policy = PolicyStore::in_data_dir(data.clone()).unwrap();
    SecretStore::open(data.secrets_file(), cfg.cipher.clone(), policy)
        .set(binding(), TEST_KEY)
        .unwrap();
    drop(data);
    let agent = start(cfg).await;
    // The model server lives as long as the agent's test.
    std::mem::forget(model);
    agent
}

/// One call asks once for the exact request, then the tool reaches its server with the key.
#[tokio::test(flavor = "multi_thread")]
async fn tool_origin_call_asks_once_and_carries_the_key() {
    let dir = tempfile::tempdir().unwrap();
    let tools = tool_server().await;
    let agent = agent_with_tool(dir.path(), &tools, 1).await;
    let outcome = within("submit", agent.submit("look it up", "r1", None))
        .await
        .unwrap();
    assert_eq!(outcome, SubmitOutcome::Parked);
    assert!(
        tools.requests().is_empty(),
        "nothing is sent before the answer"
    );
    let pending = agent.approvals().pending().unwrap();
    assert_eq!(pending.len(), 1, "{pending:?}");
    assert_eq!(pending[0].tool, "lookup");
    let fields = pidroid_core::broker::card::card_details(&pending[0].request, None);
    assert!(
        fields.contains(&("url".into(), format!("{TOOL_ORIGIN}/mcp"))),
        "{fields:?}"
    );
    assert!(
        fields.contains(&("method".into(), "POST".into())),
        "{fields:?}"
    );
    agent
        .approvals()
        .answer(&pending[0].id, ApprovalAnswer::Allow(GrantScope::Once))
        .await
        .unwrap();
    let wake = within("resume", agent.resume()).await.unwrap();
    assert!(!wake.active, "{wake:?}");
    assert_eq!(tool_results(&agent).await.last().unwrap(), "pong");
    let reqs = tools.requests();
    assert_eq!(reqs.len(), 1);
    assert_eq!(
        (reqs[0].method.as_str(), reqs[0].path.as_str()),
        ("POST", "/mcp")
    );
    let auth = reqs[0]
        .headers
        .iter()
        .find(|(k, _)| k == "authorization")
        .map(|(_, v)| v.as_str());
    assert_eq!(auth, Some(format!("Bearer {TEST_KEY}").as_str()));
    assert!(
        reqs[0]
            .headers
            .iter()
            .all(|(k, _)| k != "x-pidroid-provider"),
        "the tag is never sent"
    );
    // One card only: the lease covered the request, and the key's own hop asked for nothing else.
    assert!(agent.approvals().pending().unwrap().is_empty());
    within("close", agent.close()).await.unwrap();
}

/// A denied call never reaches the server.
#[tokio::test(flavor = "multi_thread")]
async fn tool_origin_call_denied_sends_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let tools = tool_server().await;
    let agent = agent_with_tool(dir.path(), &tools, 1).await;
    let outcome = within("submit", agent.submit("look it up", "r1", None))
        .await
        .unwrap();
    assert_eq!(outcome, SubmitOutcome::Parked);
    let pending = agent.approvals().pending().unwrap();
    agent
        .approvals()
        .answer(&pending[0].id, ApprovalAnswer::Deny(GrantScope::Once))
        .await
        .unwrap();
    within("resume", agent.resume()).await.unwrap();
    assert!(tools.requests().is_empty());
    let result = tool_results(&agent).await.pop().unwrap();
    assert!(result.contains("CapabilityDenied"), "{result}");
    within("close", agent.close()).await.unwrap();
}
