//! The record a runtime limit leaves for bug reports (`limit_log`): what ran, never content.

use crate::common;

use common::{script, test_config, within};

use pidroid_core::agent::{Agent, SubmitOutcome};
use serde_json::{json, Value};
use test_support::ScriptedServer;

const TOOL_WRITE: &str = include_str!("fixtures/anthropic_tool_write.sse");
const CAP: usize = 128 << 20;

#[tokio::test]
async fn a_heap_limit_records_what_ran_and_no_content() {
    let server = ScriptedServer::start(vec![("/v1/messages", vec![script(TOOL_WRITE)])]).await;
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = test_config(dir.path(), &server.origin());
    cfg.limits.heap_bytes = CAP;
    let agent = within("start", Agent::start(cfg)).await.unwrap();
    // The `write` call parks for approval, so its tool task is live at the limit.
    let outcome = within("submit", agent.submit("write it", "r1", None))
        .await
        .unwrap();
    assert_eq!(outcome, SubmitOutcome::Parked);

    let hog = "export function boom() { const a = []; for (;;) a.push(new Array(10000).fill(1)); }";
    within("load", agent.debug_load_module("hog", hog))
        .await
        .unwrap();
    within("boom", agent.debug_call("hog", "boom", "[]"))
        .await
        .unwrap_err();

    let log = std::fs::read_to_string(dir.path().join("runtime-limits.jsonl")).unwrap();
    let lines: Vec<&str> = log.lines().collect();
    assert_eq!(lines.len(), 1, "{log}");
    let e: Value = serde_json::from_str(lines[0]).unwrap();
    assert_eq!(e["limit"], "heap", "{log}");
    assert_eq!(e["call"], "debug", "{log}");
    assert_eq!(e["heapCapBytes"], CAP, "{log}");
    let used = e["heapUsedBytes"].as_u64().unwrap();
    assert!(used > CAP as u64 / 2 && used <= CAP as u64, "{log}");
    assert_eq!(e["tasks"]["pi.tool"], 1, "{log}");
    assert_eq!(e["tools"], json!({"write": 1}), "{log}");
    for content in ["write it", "notes.md"] {
        assert!(!log.contains(content), "{log}");
    }
}
