//! The Tinfoil built-in's `web_search` and `tinfoil_web_fetch` in the real runtime, against a scripted model: they are
//! deferred tools (loaded with `tool_search`), they refuse a call while no Tinfoil key is stored, and a call with a key
//! parks on one `net:` card for the web-search enclave's `POST /mcp`
//! whose "the agent says" line shows mode and query. The calls here are denied, so no enclave is attested or reached and
//! no key is needed (the stored key is the test key); the tools' behaviour against a mock enclave is in
//! `runtime-js/test/tinfoil.test.mjs`.

use crate::common;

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
use test_support::{ScriptedServer, Step};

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

/// With a key the call parks on one card for its `POST`, with a search's mode and query in the agent's line and a
/// fetch's page on a row of its own; a No ends the call before anything is attested or sent.
#[tokio::test(flavor = "multi_thread")]
async fn a_search_asks_first_and_shows_the_query() {
    for (tool, input, says, url) in [
        (
            "web_search",
            json!({"query": "tide times in Oslo"}),
            Some("Search the web (results) for: tide times in Oslo"),
            "https://websearch.tinfoil.sh/mcp",
        ),
        (
            "web_search",
            json!({"query": "tide times", "mode": "answer", "model": "llama3-3-70b"}),
            Some("Search the web (answer with llama3-3-70b) for: tide times"),
            // Answer mode sends the query to the inference enclave's chat model.
            "https://inference.tinfoil.sh/v1/chat/completions",
        ),
        (
            "tinfoil_web_fetch",
            json!({"urls": ["https://a.example/p"]}),
            None,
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
        assert_eq!(pending[0].agent_says.as_deref(), says, "{tool}");
        let fields = pidroid_core::broker::card::card_details(&pending[0].request, None);
        assert!(fields.contains(&("url".into(), url.into())), "{fields:?}");
        assert!(
            fields.contains(&("method".into(), "POST".into())),
            "{fields:?}"
        );
        // A fetch names a permission of the built-in's own, with a row for each page.
        let rows = pending[0].request.named().map(|n| (n.key, n.rows));
        if tool == "tinfoil_web_fetch" {
            let page = ("page".to_owned(), "https://a.example/p".to_owned());
            assert_eq!(rows, Some(("fetch-pages".to_owned(), vec![page])));
        } else {
            assert_eq!(rows, None);
        }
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

/// The web-search origin's mock: an attestation endpoint that refuses, so nothing is ever attested (a mock cannot produce
/// the signed document the verifier demands; the sealed protocol against a mock enclave is in
/// `runtime-js/test/tinfoil.test.mjs`).
async fn refusing_enclave() -> ScriptedServer {
    ScriptedServer::start(vec![(
        "/.well-known/tinfoil-attestation",
        (0..4)
            .map(|_| {
                vec![
                    Step::Status(503),
                    Step::Header("content-type", "text/plain".to_string()),
                    Step::Chunk(b"no attestation here".to_vec()),
                    Step::End,
                ]
            })
            .collect(),
    )])
    .await
}

/// An agent with a stored key whose model loads the web tools, then makes `calls` in turn; the web-search origin is
/// rewritten to `web`.
async fn agent_calling_all(
    dir: &std::path::Path,
    calls: Vec<(&str, Value)>,
    web: &ScriptedServer,
) -> Agent {
    start(config_calling_all(dir, calls, web).await).await
}

/// The config of `agent_calling_all`'s agent, for a test that restarts it.
async fn config_calling_all(
    dir: &std::path::Path,
    calls: Vec<(&str, Value)>,
    web: &ScriptedServer,
) -> AgentConfig {
    let mut scripts = vec![script(&tool_calls_sse(&[(
        "tool_search",
        json!({"query": "web_search tinfoil_web_fetch"}),
    )]))];
    scripts.extend(
        calls
            .iter()
            .map(|(t, i)| script(&tool_calls_sse(&[(t, i.clone())]))),
    );
    scripts.extend((0..4).map(|_| script(HELLO)));
    let model = ScriptedServer::start(vec![("/v1/messages", scripts)]).await;
    let mut cfg = test_config(dir, &model.origin());
    cfg.origin_rewrites
        .push(("https://websearch.tinfoil.sh".into(), web.origin()));
    let data = Arc::new(DataDir::open(dir.to_path_buf()).unwrap());
    let policy = PolicyStore::in_data_dir(data.clone()).unwrap();
    SecretStore::open(data.secrets_file(), cfg.cipher.clone(), policy)
        .set(binding(), TEST_KEY)
        .unwrap();
    drop(data);
    std::mem::forget(model);
    cfg
}

/// Answers every pending card Allow with `scope`; returns their paths.
async fn allow_all(agent: &Agent, scope: GrantScope) -> Vec<String> {
    let pending = agent.approvals().pending().unwrap();
    for p in &pending {
        agent
            .approvals()
            .answer(&p.id, ApprovalAnswer::Allow(scope))
            .await
            .unwrap();
    }
    pending
        .iter()
        .map(|p| p.request.path().as_str().to_string())
        .collect()
}

/// An allowed search leaves the runtime through real egress. The search card covers `POST /mcp`; before that, the
/// enclave's attestation document is fetched, a request of its own (its nonce is in the URL) that asks on its own card
/// and names the call. Both carry the stored key and not the provider tag. The mock refuses to attest, so the call ends
/// with an attestation error and the query is never sent.
#[tokio::test(flavor = "multi_thread")]
async fn an_allowed_search_reaches_the_enclave_through_egress() {
    let dir = tempfile::tempdir().unwrap();
    let web = refusing_enclave().await;
    let agent = agent_calling_all(
        dir.path(),
        vec![("web_search", json!({"query": "tide times"}))],
        &web,
    )
    .await;
    let outcome = within("submit", agent.submit("go", "r1", None))
        .await
        .unwrap();
    assert_eq!(outcome, SubmitOutcome::Parked);
    assert!(
        web.requests().is_empty(),
        "nothing is sent before the answer"
    );
    let asked = allow_all(&agent, GrantScope::Once).await;
    assert_eq!(asked, ["/net/https/sh.tinfoil.websearch/mcp"]);
    let wake = within("resume", agent.resume()).await.unwrap();
    assert!(wake.waiting_on_user, "{wake:?}");
    assert!(
        web.requests().is_empty(),
        "the attestation fetch asks first"
    );
    let pending = agent.approvals().pending().unwrap();
    assert_eq!(pending.len(), 1, "{pending:?}");
    assert_eq!(pending[0].tool, "web_search", "the card names the call");
    assert_eq!(
        pending[0].request.path().as_str(),
        "/net/https/sh.tinfoil.websearch/.well-known/tinfoil-attestation"
    );
    // The verifier tries again after a refusal, each try a fetch of its own with a new nonce, asking on its own card.
    for _ in 0..3 {
        if agent.approvals().pending().unwrap().is_empty() {
            break;
        }
        allow_all(&agent, GrantScope::Once).await;
        within("resume", agent.resume()).await.unwrap();
    }
    let reqs = web.requests();
    assert!(!reqs.is_empty());
    for r in &reqs {
        assert_eq!(r.path, "/.well-known/tinfoil-attestation");
        let auth = r.headers.iter().find(|(k, _)| k == "authorization");
        assert_eq!(
            auth.map(|(_, v)| v.as_str()),
            Some(format!("Bearer {TEST_KEY}").as_str())
        );
        assert!(r.headers.iter().all(|(k, _)| k != "x-pidroid-provider"));
    }
    assert!(agent.approvals().pending().unwrap().is_empty());
    let result = tool_results(&agent).await.pop().unwrap();
    assert!(
        result.contains("503") || result.contains("attest"),
        "{result}"
    );
    within("close", agent.close()).await.unwrap();
}

/// A lasting permission given on a search card (`call POST /mcp`, the grant released versions also wrote for a fetch)
/// covers no fetch: the fetch asks on a card of its own, which shows each address in full.
#[tokio::test(flavor = "multi_thread")]
async fn a_search_grant_never_covers_a_fetch() {
    let dir = tempfile::tempdir().unwrap();
    let web = refusing_enclave().await;
    // As long as the tool takes.
    let page = format!("https://a.example/{}", "x".repeat(2000 - 18));
    let agent = agent_calling_all(
        dir.path(),
        vec![
            ("web_search", json!({"query": "tide times"})),
            ("tinfoil_web_fetch", json!({"urls": [page]})),
        ],
        &web,
    )
    .await;
    let outcome = within("submit", agent.submit("go", "r1", None))
        .await
        .unwrap();
    assert_eq!(outcome, SubmitOutcome::Parked);
    // The search's card, then the attestation fetch's: both given Always.
    let mut cards = vec![];
    for _ in 0..2 {
        cards.extend(allow_all(&agent, GrantScope::Always).await);
        within("resume", agent.resume()).await.unwrap();
    }
    assert_eq!(cards.len(), 2, "{cards:?}");
    let sent = web.requests().len();
    let pending = agent.approvals().pending().unwrap();
    assert_eq!(pending.len(), 1, "{pending:?}");
    assert_eq!(pending[0].tool, "tinfoil_web_fetch");
    assert!(pending[0].always_allowed && pending[0].conversation_allowed);
    assert_eq!(
        pidroid_core::broker::card::card_details(&pending[0].request, None),
        [
            ("method".to_string(), "POST".to_string()),
            (
                "url".to_string(),
                "https://websearch.tinfoil.sh/mcp".to_string()
            ),
        ]
    );
    let named = pending[0].request.named().expect("a named permission");
    assert_eq!(
        (named.ext.as_str(), named.key.as_str(), named.rows),
        ("tinfoil", "fetch-pages", vec![("page".to_owned(), page)])
    );
    agent
        .approvals()
        .answer(&pending[0].id, ApprovalAnswer::Deny(GrantScope::Once))
        .await
        .unwrap();
    within("resume", agent.resume()).await.unwrap();
    let result = tool_results(&agent).await.pop().unwrap();
    assert!(result.contains("CapabilityDenied"), "{result}");
    assert_eq!(web.requests().len(), sent, "nothing went out for the fetch");
    within("close", agent.close()).await.unwrap();
}

/// A lasting permission given for an answer-mode search that opens no page (`call POST /v1/chat/completions`) covers no
/// search that may open pages: that one asks on a card of its own, which says so.
#[tokio::test(flavor = "multi_thread")]
async fn a_plain_search_grant_never_covers_page_opening() {
    let dir = tempfile::tempdir().unwrap();
    let enclave = refusing_enclave().await;
    let mut cfg = config_calling_all(
        dir.path(),
        vec![
            (
                "web_search",
                json!({"query": "tide times", "mode": "answer"}),
            ),
            (
                "web_search",
                json!({"query": "tide times", "mode": "answer", "open_pages": true}),
            ),
        ],
        &enclave,
    )
    .await;
    cfg.origin_rewrites
        .push(("https://inference.tinfoil.sh".into(), enclave.origin()));
    let agent = start(cfg).await;
    let outcome = within("submit", agent.submit("go", "r1", None))
        .await
        .unwrap();
    assert_eq!(outcome, SubmitOutcome::Parked);
    // The plain search's card, given Always. The inference enclave's attestation is the provider's own request and
    // asks nothing.
    let cards = allow_all(&agent, GrantScope::Always).await;
    assert_eq!(cards.len(), 1, "{cards:?}");
    within("resume", agent.resume()).await.unwrap();
    let sent = enclave.requests().len();
    let pending = agent.approvals().pending().unwrap();
    assert_eq!(pending.len(), 1, "{pending:?}");
    let named = pending[0].request.named().expect("a named permission");
    assert_eq!(
        (named.ext.as_str(), named.key.as_str()),
        ("tinfoil", "open-pages")
    );
    assert!(pending[0].always_allowed && pending[0].conversation_allowed);
    let what = pidroid_core::broker::card::card_what("web_search", &pending[0].request, None);
    assert_eq!(
        what.text,
        "web_search wants to use a permission of tinfoil to send a request that may not be reversible to inference.tinfoil.sh"
    );
    agent
        .approvals()
        .answer(&pending[0].id, ApprovalAnswer::Deny(GrantScope::Once))
        .await
        .unwrap();
    within("resume", agent.resume()).await.unwrap();
    let result = tool_results(&agent).await.pop().unwrap();
    assert!(result.contains("CapabilityDenied"), "{result}");
    assert_eq!(enclave.requests().len(), sent, "nothing went out");
    within("close", agent.close()).await.unwrap();
}

/// Always on a fetch's own card: the next fetch raises no card of its own (the attestation document, already allowed,
/// is fetched at once).
#[tokio::test(flavor = "multi_thread")]
async fn a_lasting_fetch_allow_covers_the_next_fetch() {
    let dir = tempfile::tempdir().unwrap();
    let web = refusing_enclave().await;
    let agent = agent_calling_all(
        dir.path(),
        vec![
            (
                "tinfoil_web_fetch",
                json!({"urls": ["https://a.example/p"]}),
            ),
            (
                "tinfoil_web_fetch",
                json!({"urls": ["https://b.example/q"]}),
            ),
        ],
        &web,
    )
    .await;
    let outcome = within("submit", agent.submit("go", "r1", None))
        .await
        .unwrap();
    assert_eq!(outcome, SubmitOutcome::Parked);
    // The first fetch's card, then the attestation fetch's: both given Always.
    let mut cards = vec![];
    for _ in 0..2 {
        cards.extend(allow_all(&agent, GrantScope::Always).await);
        within("resume", agent.resume()).await.unwrap();
    }
    assert_eq!(cards.len(), 2, "{cards:?}");
    assert!(agent.approvals().pending().unwrap().is_empty());
    // The second fetch ran: it ends as the first did, with the enclave's refusal.
    let results = tool_results(&agent).await;
    let last = results.last().expect("a tool result");
    assert!(
        last.contains("503") || last.contains("attest"),
        "{results:#?}"
    );
    within("close", agent.close()).await.unwrap();
}

/// A fetch cut off by a restart is not run again: a rerun would skip the gate that asks about the pages, and its `POST`
/// could go out on a lasting search permission with no card. The call ends `interrupted`.
#[tokio::test(flavor = "multi_thread")]
async fn a_fetch_cut_off_by_a_restart_is_not_run_again() {
    let dir = tempfile::tempdir().unwrap();
    let web = refusing_enclave().await;
    let cfg = config_calling_all(
        dir.path(),
        vec![(
            "tinfoil_web_fetch",
            json!({"urls": ["https://a.example/p"]}),
        )],
        &web,
    )
    .await;
    let agent = start(cfg.clone()).await;
    let outcome = within("submit", agent.submit("go", "r1", None))
        .await
        .unwrap();
    assert_eq!(outcome, SubmitOutcome::Parked);
    // The fetch's card; the call then runs and waits on the attestation fetch's.
    allow_all(&agent, GrantScope::Once).await;
    let wake = within("resume", agent.resume()).await.unwrap();
    assert!(wake.waiting_on_user, "{wake:?}");
    within("close", agent.close()).await.unwrap();

    let agent = start(cfg).await;
    let wake = within("resume", agent.resume()).await.unwrap();
    assert!(!wake.waiting_on_user, "{wake:?}");
    let result = tool_results(&agent).await.pop().unwrap();
    assert!(
        result.contains("Tool tinfoil_web_fetch was interrupted"),
        "{result}"
    );
    assert!(agent.approvals().pending().unwrap().is_empty());
    assert!(web.requests().is_empty(), "the call did not run again");
    within("close", agent.close()).await.unwrap();
}
