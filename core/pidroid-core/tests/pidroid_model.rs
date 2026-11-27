//! `pidroid:model`: the advisory `model_check` host function (`model:<provider>`, the
//! `maxTokens` bounds) and one model request from JS through pi-ai and Rust egress (plan 1d
//! Task 2).

mod common;

use std::path::Path;
use std::time::Duration;

use common::test_config;
use pidroid_core::agent::Agent;
use pidroid_core::policy::PolicyStore;
use pidroid_core::runtime::Message;
use serde_json::{json, Value};
use test_support::{ScriptedServer, Step};

const HELLO: &str = include_str!("fixtures/anthropic_hello.sse");

/// A fixture as one `Chunk` per SSE event, then `End`.
fn script(fixture: &str) -> Vec<Step> {
    let mut steps: Vec<Step> = fixture
        .split_inclusive("\n\n")
        .map(|ev| Step::Chunk(ev.as_bytes().to_vec()))
        .collect();
    steps.push(Step::End);
    steps
}

/// Every request gets the hello fixture.
async fn server() -> ScriptedServer {
    ScriptedServer::start(vec![("/v1/messages", vec![script(HELLO), script(HELLO)])]).await
}

async fn within<T>(what: &str, f: impl std::future::Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(60), f)
        .await
        .unwrap_or_else(|_| panic!("{what} did not finish within 60 s"))
}

async fn start(dir: &Path, server: &ScriptedServer) -> Agent {
    within("start", Agent::start(test_config(dir, &server.origin())))
        .await
        .unwrap()
}

/// One raw host call, as JS would make it; `Err` is the message JS would see.
async fn call(agent: &Agent, name: &str, args: Value) -> Result<Value, String> {
    let out = agent
        .debug_host_call(name, Message::json(args.to_string()))
        .await?;
    Ok(serde_json::from_str(&out.json).unwrap())
}

fn assert_code(res: Result<Value, String>, code: &str) {
    match res {
        Err(msg) => assert!(
            msg.starts_with(&format!("{code}:")),
            "expected {code}, got {msg}"
        ),
        Ok(v) => panic!("expected {code}, got Ok({v})"),
    }
}

/// `debugModelComplete(req)`: `bind("model-probe").complete(req)` in the runtime.
async fn complete(agent: &Agent, req: Value) -> Result<Value, String> {
    let out = within(
        "debugModelComplete",
        agent.debug_call("agent", "debugModelComplete", &json!([req]).to_string()),
    )
    .await
    .map_err(|e| e.to_string())?;
    Ok(serde_json::from_str(&out).unwrap())
}

#[tokio::test]
async fn complete_goes_through_egress() {
    let server = server().await;
    let dir = tempfile::tempdir().unwrap();
    let agent = start(dir.path(), &server).await;
    let before = agent.budget().status().requests;
    let out = complete(
        &agent,
        json!({"messages": [{"role": "user", "text": "hi"}]}),
    )
    .await
    .unwrap();
    assert_eq!(out, json!({"text": "Hello there."}));
    let reqs = server.requests();
    assert_eq!(reqs.len(), 1, "one request, no retries");
    let r = &reqs[0];
    assert!(
        r.headers.contains(&("x-api-key".into(), "test-key".into())),
        "Rust injected the key: {:?}",
        r.headers
    );
    let body: Value = serde_json::from_slice(&r.body).unwrap();
    assert_eq!(body["model"], "claude-haiku-5-5");
    assert_eq!(body["max_tokens"], 1024, "the default");
    assert!(!String::from_utf8_lossy(&r.body).contains("pidroid-secret"));
    assert_eq!(agent.budget().status().requests, before + 1);

    // A system prompt, an earlier exchange and a token cap reach the request.
    complete(
        &agent,
        json!({
            "system": "Be brief.",
            "messages": [
                {"role": "user", "text": "hi"},
                {"role": "assistant", "text": "hello"},
                {"role": "user", "text": "again"},
            ],
            "maxTokens": 4096,
        }),
    )
    .await
    .unwrap();
    let reqs = server.requests();
    assert_eq!(reqs.len(), 2);
    let body: Value = serde_json::from_slice(&reqs[1].body).unwrap();
    assert_eq!(body["max_tokens"], 4096);
    assert!(body["system"].to_string().contains("Be brief."), "{body}");
    assert_eq!(body["messages"].as_array().unwrap().len(), 3, "{body}");
    assert_eq!(body["messages"][1]["role"], "assistant", "{body}");
    assert_eq!(agent.budget().status().requests, before + 2);
    within("close", agent.close()).await.unwrap();
}

#[tokio::test]
async fn other_provider_denied() {
    let server = server().await;
    let dir = tempfile::tempdir().unwrap();
    let agent = start(dir.path(), &server).await;
    let ok = call(
        &agent,
        "model_check",
        json!({"provider": "anthropic", "ext": "t"}),
    )
    .await
    .unwrap();
    assert_eq!(
        ok,
        json!({"provider": "anthropic", "modelId": "claude-haiku-5-5", "maxTokens": 1024})
    );
    let res = call(
        &agent,
        "model_check",
        json!({"provider": "openai", "ext": "t"}),
    )
    .await;
    assert_code(res, "CapabilityDenied");
    // A provider that is no capability name at all is refused too.
    for bad in [json!("Open AI"), json!(""), json!(7), Value::Null] {
        let res = call(&agent, "model_check", json!({"provider": bad, "ext": "t"})).await;
        assert!(res.is_err(), "{bad}: {res:?}");
    }
    assert!(server.requests().is_empty());
    within("close", agent.close()).await.unwrap();

    let policy = PolicyStore::open(&dir.path().join("policy/policy.db")).unwrap();
    let rows = policy.audit_tail(100).unwrap();
    assert!(
        rows.iter().any(|r| r.kind == "CapabilityDenied"
            && r.ext.as_deref() == Some("t")
            && r.detail["capability"] == "model:openai"),
        "{rows:?}"
    );
}

#[tokio::test]
async fn max_tokens_bounds() {
    let server = server().await;
    let dir = tempfile::tempdir().unwrap();
    let agent = start(dir.path(), &server).await;
    for n in [json!(0), json!(5000), json!(-1), json!(1.5), json!("10")] {
        let err = complete(
            &agent,
            json!({"messages": [{"role": "user", "text": "hi"}], "maxTokens": n}),
        )
        .await
        .unwrap_err();
        assert!(err.contains("invalid:"), "{n}: {err}");
        assert_code(
            call(
                &agent,
                "model_check",
                json!({"provider": "anthropic", "ext": "t", "maxTokens": n}),
            )
            .await,
            "invalid",
        );
    }
    assert!(server.requests().is_empty(), "nothing was sent");
    assert_eq!(agent.budget().status().requests, 0);
    // The bounds themselves are accepted.
    for n in [1, 4096] {
        let v = call(
            &agent,
            "model_check",
            json!({"provider": "anthropic", "ext": "t", "maxTokens": n}),
        )
        .await
        .unwrap();
        assert_eq!(v["maxTokens"], n);
    }
    within("close", agent.close()).await.unwrap();
}
