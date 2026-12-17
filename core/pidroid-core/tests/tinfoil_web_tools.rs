//! The Tinfoil built-in's `web_search` and `tinfoil_web_fetch` in the real runtime, against a scripted model: they are
//! deferred tools (loaded with `tool_search`), they refuse a call while no Tinfoil key is stored, and a call with a key
//! parks on one `net:` card for the web-search enclave's `POST /mcp`
//! whose "the agent says" line shows mode and query. The calls here are denied, so no enclave is attested or reached and
//! no key is needed (the stored key is the test key); the tools' behaviour against a mock enclave is in
//! `runtime-js/test/tinfoil.test.mjs`.

mod common;

use std::sync::Arc;
use std::time::Duration;

use common::{script, test_config, tool_calls_sse, tool_results, within, TEST_KEY};
use pidroid_core::agent::{Agent, AgentConfig, AgentError, SubmitOutcome};
use pidroid_core::broker::{ApprovalAnswer, GrantScope};
use pidroid_core::datadir::DataDir;
use pidroid_core::egress::{AuthSlot, SecretBinding};
use pidroid_core::policy::PolicyStore;
use pidroid_core::secrets::SecretStore;
use serde_json::{json, Value};
use test_support::ScriptedServer;

const HELLO: &str = include_str!("fixtures/anthropic_hello.sse");

/// The binding Tinfoil's manifest gives its key: the inference origin and the web-search origin.
fn binding() -> SecretBinding {
    SecretBinding {
        name: "provider-ext-tinfoil".into(),
        origins: vec![
            "https://inference.tinfoil.sh".into(),
            "https://websearch.tinfoil.sh".into(),
        ],
        auths: vec![AuthSlot {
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

/// An agent whose model calls `tool` with `input`, with a Tinfoil key stored when `keyed`.
async fn agent_calling(dir: &std::path::Path, tool: &str, input: Value, keyed: bool) -> Agent {
    let model = ScriptedServer::start(vec![(
        "/v1/messages",
        vec![
            script(&tool_calls_sse(&[("tool_search", json!({"query": tool}))])),
            script(&tool_calls_sse(&[(tool, input)])),
            script(HELLO),
        ],
    )])
    .await;
    let cfg = test_config(dir, &model.origin());
    if keyed {
        let data = Arc::new(DataDir::open(dir.to_path_buf()).unwrap());
        let policy = PolicyStore::in_data_dir(data.clone()).unwrap();
        SecretStore::open(data.secrets_file(), cfg.cipher.clone(), policy)
            .set(binding(), TEST_KEY)
            .unwrap();
    }
    // The model server lives as long as the test.
    std::mem::forget(model);
    start(cfg).await
}

/// Without a key the call is refused with a message naming the key, and no card is asked.
#[tokio::test(flavor = "multi_thread")]
async fn a_call_without_a_tinfoil_key_is_refused() {
    for (tool, input) in [
        ("web_search", json!({"query": "tide times"})),
        ("tinfoil_web_fetch", json!({"urls": ["https://a.example/"]})),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let agent = agent_calling(dir.path(), tool, input, false).await;
        let outcome = within("submit", agent.submit("go", "r1", None))
            .await
            .unwrap();
        assert_eq!(outcome, SubmitOutcome::Answered, "{tool}");
        assert!(agent.approvals().pending().unwrap().is_empty(), "{tool}");
        let result = tool_results(&agent).await.pop().unwrap();
        assert!(result.contains("Tinfoil key"), "{result}");
        assert!(!result.contains("CapabilityDenied"), "{result}");
        within("close", agent.close()).await.unwrap();
    }
}

/// With a key the call parks on one card for the enclave's `POST /mcp`, with what is sent in the agent's line; a No
/// ends the call before anything is attested or sent.
#[tokio::test(flavor = "multi_thread")]
async fn a_search_asks_first_and_shows_the_query() {
    for (tool, input, says, url) in [
        (
            "web_search",
            json!({"query": "tide times in Oslo"}),
            "Search the web (results) for: tide times in Oslo",
            "https://websearch.tinfoil.sh/mcp",
        ),
        (
            "web_search",
            json!({"query": "tide times", "mode": "answer", "model": "llama3-3-70b"}),
            "Search the web (answer with llama3-3-70b) for: tide times",
            // Answer mode sends the query to the inference enclave's chat model.
            "https://inference.tinfoil.sh/v1/chat/completions",
        ),
        (
            "tinfoil_web_fetch",
            json!({"urls": ["https://a.example/p"]}),
            "Fetch 1 page(s): https://a.example/p",
            "https://websearch.tinfoil.sh/mcp",
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let agent = agent_calling(dir.path(), tool, input, true).await;
        let outcome = within("submit", agent.submit("go", "r1", None))
            .await
            .unwrap();
        assert_eq!(outcome, SubmitOutcome::Parked, "{tool}");
        let pending = agent.approvals().pending().unwrap();
        assert_eq!(pending.len(), 1, "{pending:?}");
        assert_eq!(pending[0].tool, tool);
        assert_eq!(pending[0].agent_says.as_deref(), Some(says));
        let fields = pidroid_core::broker::card::card_details(&pending[0].request, None);
        assert!(fields.contains(&("url".into(), url.into())), "{fields:?}");
        assert!(
            fields.contains(&("method".into(), "POST".into())),
            "{fields:?}"
        );
        agent
            .approvals()
            .answer(&pending[0].id, ApprovalAnswer::Deny(GrantScope::Once))
            .await
            .unwrap();
        within("resume", agent.resume()).await.unwrap();
        let result = tool_results(&agent).await.pop().unwrap();
        assert!(result.contains("CapabilityDenied"), "{result}");
        within("close", agent.close()).await.unwrap();
    }
}
