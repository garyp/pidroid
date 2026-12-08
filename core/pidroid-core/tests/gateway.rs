//! The model gateway: daily request and byte caps at local midnight, and usage from Durable
//! (Task 15, spec §7.5).

mod common;

use common::within;

use std::sync::Arc;

use common::{key_header, keyed_row, net, test_config};
use pidroid_core::agent::{Agent, AgentConfig};
use pidroid_core::broker::capability::Mode;
use pidroid_core::broker::{GrantScope, GrantSpec, ManualClock, Target};
use pidroid_core::gateway::{budget_line, BudgetLimits, ModelBudget};
use pidroid_core::policy::{NoticeKind, PolicyStore};
use pidroid_core::runtime::Message;
use serde_json::{json, Value};
use test_support::{ScriptedServer, Step};

const FIXTURE: &str = include_str!("fixtures/anthropic_hello.sse");
const ANTHROPIC: &str = "https://api.anthropic.com";
/// 2026-11-25T12:00Z.
const NOON_UTC: u64 = 1_795_608_000_000;
const HOUR: u64 = 3_600_000;

fn hello_script() -> Vec<Step> {
    let mut steps: Vec<Step> = FIXTURE
        .split_inclusive("\n\n")
        .map(|ev| Step::Chunk(ev.as_bytes().to_vec()))
        .collect();
    steps.push(Step::End);
    steps
}

/// `/v1/messages` answering `n` turns with the hello fixture, and `/v1/ping` answering "ok".
async fn server(n: usize) -> ScriptedServer {
    ScriptedServer::start(vec![
        ("/v1/messages", (0..n).map(|_| hello_script()).collect()),
        (
            "/v1/ping",
            (0..20)
                .map(|_| vec![Step::Chunk(b"ok".to_vec()), Step::End])
                .collect(),
        ),
    ])
    .await
}

async fn start(dir: &std::path::Path, server: &ScriptedServer) -> Agent {
    within("start", Agent::start(test_config(dir, &server.origin())))
        .await
        .unwrap()
}

fn limits(daily_requests: Option<u64>, daily_bytes: Option<u64>) -> BudgetLimits {
    BudgetLimits {
        daily_requests,
        daily_bytes,
    }
}

fn notices(agent: &Agent, kind: NoticeKind) -> Vec<Value> {
    agent
        .notices()
        .unwrap()
        .into_iter()
        .filter(|n| n.kind == kind)
        .map(|n| n.detail)
        .collect()
}

/// `Budget` audit rows of level `level`, read after the agent is closed.
fn budget_audits(dir: &std::path::Path, level: &str) -> usize {
    let policy = PolicyStore::open(&dir.join("policy/policy.db")).unwrap();
    policy
        .audit_tail(10_000)
        .unwrap()
        .into_iter()
        .filter(|r| r.kind == "Budget" && r.detail["level"] == level)
        .count()
}

/// One raw `fetch_open` through the agent's host table; `Err` is what JS would see.
async fn fetch(agent: &Agent, method: &str, url: &str) -> Result<u64, String> {
    // Phase 2i (Q16): a request to a provider's route names its provider; a keyed one by its
    // key (Phase 4 Task 9, F3(c): its tag alone is refused).
    let headers = if url.starts_with(ANTHROPIC) {
        json!([key_header(&keyed_row().unwrap().id)])
    } else {
        json!([])
    };
    let args = json!({"method": method, "url": url, "headers": headers, "body": null});
    let out = agent
        .debug_host_call("fetch_open", Message::json(args.to_string()))
        .await?;
    let v: Value = serde_json::from_str(&out.json).unwrap();
    Ok(v["id"].as_u64().unwrap())
}

/// Reads body `id` to the end; returns its length.
async fn read_all(agent: &Agent, id: u64) -> usize {
    let mut n = 0;
    loop {
        let out = agent
            .debug_host_call("fetch_read", Message::json(json!({ "id": id }).to_string()))
            .await
            .unwrap();
        let v: Value = serde_json::from_str(&out.json).unwrap();
        if v["done"] == true {
            return n;
        }
        n += out.bufs.iter().map(Vec::len).sum::<usize>();
    }
}

/// A budget over a fresh `policy.db` (kept, so it can be reopened) on `clock`.
fn budget(clock: &Arc<ManualClock>) -> (Arc<ModelBudget>, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap().keep();
    let path = dir.join("policy.db");
    let policy = PolicyStore::open(&path).unwrap();
    (ModelBudget::new(policy, clock.clone()), path)
}

#[tokio::test]
async fn request_cap() {
    let server = server(3).await;
    let dir = tempfile::tempdir().unwrap();
    let agent = start(dir.path(), &server).await;
    agent
        .budget()
        .set_limits(limits(Some(2), Some(1 << 30)))
        .unwrap();
    within("turn 1", agent.submit("hello", "r1", None))
        .await
        .unwrap();
    within("turn 2", agent.submit("hello", "r2", None))
        .await
        .unwrap();
    let err = within("turn 3", agent.submit("hello", "r3", None))
        .await
        .unwrap_err();
    assert!(err.to_string().contains("BudgetExceeded"), "{err}");
    assert_eq!(server.requests().len(), 2, "the third is refused unsent");
    assert_eq!(agent.budget().status().requests, 2);
    assert_eq!(notices(&agent, NoticeKind::BudgetCap).len(), 1);
    within("close", agent.close()).await.unwrap();
    assert_eq!(budget_audits(dir.path(), "cap"), 1);
}

#[tokio::test]
async fn warn_at_80() {
    let server = server(0).await;
    let dir = tempfile::tempdir().unwrap();
    let agent = start(dir.path(), &server).await;
    agent.budget().set_limits(limits(Some(5), None)).unwrap();
    let url = format!("{ANTHROPIC}/v1/ping");
    for i in 1..=5 {
        fetch(&agent, "GET", &url).await.unwrap();
        let warned = notices(&agent, NoticeKind::BudgetWarning).len();
        assert_eq!(warned, usize::from(i >= 4), "after request {i}");
    }
    assert!(notices(&agent, NoticeKind::BudgetCap).is_empty());
    let err = fetch(&agent, "GET", &url).await.unwrap_err();
    assert!(err.starts_with("BudgetExceeded: "), "{err}");
    assert_eq!(server.requests().len(), 5);
}

/// Review Focus 5: a cap is checked when a request starts, so a response already streaming
/// finishes.
#[tokio::test]
async fn cap_crossed_mid_stream() {
    let server = server(2).await;
    let dir = tempfile::tempdir().unwrap();
    let agent = start(dir.path(), &server).await;
    agent
        .budget()
        .set_limits(limits(Some(1_000), Some(1_500)))
        .unwrap();
    within("turn 1", agent.submit("hello", "r1", None))
        .await
        .unwrap();
    let after = agent.budget().status();
    assert!(after.bytes > 1_500, "{}", after.bytes);
    assert_eq!(
        within("transcript", agent.transcript())
            .await
            .unwrap()
            .len(),
        2,
        "turn 1 completed"
    );
    let err = within("turn 2", agent.submit("hello", "r2", None))
        .await
        .unwrap_err();
    assert!(err.to_string().contains("BudgetExceeded"), "{err}");
    assert_eq!(server.requests().len(), 1);
    assert_eq!(notices(&agent, NoticeKind::BudgetCap).len(), 1);
}

/// Every request to the provider origin counts, whatever method and path, with its request
/// and response bytes.
#[tokio::test]
async fn any_provider_request_counted() {
    let server = server(0).await;
    let dir = tempfile::tempdir().unwrap();
    let agent = start(dir.path(), &server).await;
    let id = fetch(&agent, "DELETE", &format!("{ANTHROPIC}/v1/ping"))
        .await
        .unwrap();
    assert_eq!(read_all(&agent, id).await, 2);
    let s = agent.budget().status();
    assert_eq!((s.requests, s.bytes), (1, 2));
}

#[tokio::test]
async fn day_rolls_over() {
    let clock = Arc::new(ManualClock::new(NOON_UTC));
    let (b, path) = budget(&clock);
    b.set_limits(limits(Some(1), None)).unwrap();
    b.admit(10).unwrap();
    assert!(b
        .admit(0)
        .unwrap_err()
        .to_string()
        .contains("BudgetExceeded"));
    assert_eq!(b.status().day, "2026-11-25");
    clock.advance_ms(12 * HOUR);
    b.admit(0).unwrap();
    let s = b.status();
    assert_eq!((s.day.as_str(), s.requests, s.bytes), ("2026-11-26", 1, 0));
    // Counts and limits are stored, not held in memory.
    let again = ModelBudget::new(PolicyStore::open(&path).unwrap(), clock.clone());
    assert_eq!(again.status().requests, 1);
    assert_eq!(again.status().limits.daily_requests, Some(1));
    assert!(again.admit(0).is_err());
}

#[tokio::test]
async fn local_midnight_not_utc() {
    // 2026-11-25T23:30Z is 08:30 on the 26th at UTC+09:00.
    let clock = Arc::new(ManualClock::new(1_795_649_400_000));
    clock.set_offset_secs(32_400);
    let (b, _) = budget(&clock);
    b.set_limits(limits(Some(1), None)).unwrap();
    b.admit(0).unwrap();
    assert!(b.admit(0).is_err());
    assert_eq!(b.status().day, "2026-11-26");
    // UTC midnight crossed: the same local day.
    clock.set_ms(1_795_653_000_000);
    assert!(b.admit(0).is_err());
    // Local 23:59.
    clock.set_ms(1_795_705_140_000);
    assert!(b.admit(0).is_err());
    // Local midnight.
    clock.set_ms(1_795_705_200_000);
    b.admit(0).unwrap();
    assert_eq!(b.status().day, "2026-11-27");
}

#[tokio::test]
async fn lifted_cap() {
    let clock = Arc::new(ManualClock::new(NOON_UTC));
    let (b, _) = budget(&clock);
    b.set_limits(limits(None, None)).unwrap();
    for _ in 0..10 {
        b.admit(1 << 40).unwrap();
    }
    assert_eq!(b.status().requests, 10);
}

/// W7 (`DESIGN`, Decision 25): a fresh budget allows 300 requests and 100 MiB a day.
#[tokio::test]
async fn default_limits_300_100mib() {
    assert_eq!(
        BudgetLimits::default(),
        limits(Some(300), Some(104_857_600))
    );
    let clock = Arc::new(ManualClock::new(NOON_UTC));
    let (b, _) = budget(&clock);
    assert_eq!(b.status().limits, limits(Some(300), Some(100 << 20)));
    for _ in 0..300 {
        b.admit(0).unwrap();
    }
    let err = b.admit(0).unwrap_err();
    assert!(err.to_string().starts_with("BudgetExceeded: "), "{err}");
}

/// The Copy line (Phase 4b G11, G18, F19) follows the saved limits: bytes shown as whole MB
/// (bytes / 1,048,576, never rounded up to a decimal), either limit alone, or none.
#[test]
fn budget_line_follows_limits() {
    let tail = "This is not a limit in money. Change it in Settings \u{2192} Budgets.";
    assert_eq!(
        budget_line(&BudgetLimits::default()),
        format!("PiDroid stops calling AI providers after 300 requests or 100 MB a day. {tail}")
    );
    assert_eq!(
        budget_line(&limits(Some(1_500), Some(2 << 30))),
        format!(
            "PiDroid stops calling AI providers after 1,500 requests or 2,048 MB a day. {tail}"
        )
    );
    assert_eq!(
        budget_line(&limits(Some(1), None)),
        format!("PiDroid stops calling AI providers after 1 request a day. {tail}")
    );
    assert_eq!(
        budget_line(&limits(None, Some(100 << 20))),
        format!("PiDroid stops calling AI providers after 100 MB a day. {tail}")
    );
    assert_eq!(
        budget_line(&limits(None, None)),
        "PiDroid has no daily limit on calls to AI providers. Change it in Settings \u{2192} Budgets."
    );
}

#[tokio::test]
async fn byte_cap() {
    let clock = Arc::new(ManualClock::new(NOON_UTC));
    let (b, _) = budget(&clock);
    b.set_limits(limits(None, Some(100))).unwrap();
    b.admit(50).unwrap();
    b.add_bytes(50);
    let err = b.admit(0).unwrap_err();
    assert!(err.to_string().starts_with("BudgetExceeded: "), "{err}");
}

#[tokio::test]
async fn non_model_origin_not_counted() {
    let server = server(0).await;
    let o = server.origin();
    let dir = tempfile::tempdir().unwrap();
    let agent = start(dir.path(), &server).await;
    agent
        .grants()
        .set(GrantSpec {
            capability: net(&o),
            target: Target::Any,
            mode: Mode::Allow,
            scope: GrantScope::Always,
        })
        .unwrap();
    let id = fetch(&agent, "GET", &format!("{o}/v1/ping")).await.unwrap();
    assert_eq!(read_all(&agent, id).await, 2);
    let s = agent.budget().status();
    assert_eq!((s.requests, s.bytes), (0, 0));
}

#[tokio::test]
async fn usage_reported() {
    let server = server(1).await;
    let dir = tempfile::tempdir().unwrap();
    let agent = start(dir.path(), &server).await;
    within("turn", agent.submit("hello", "r1", None))
        .await
        .unwrap();
    let usage = within("usage", agent.usage()).await.unwrap();
    let first = agent.models().await.unwrap().remove(0).id;
    let provider = keyed_row().unwrap().id;
    assert!(
        usage["models"][format!("{provider}/{first}")].is_object(),
        "{usage}"
    );
}

/// The agent's budget uses the configured clock's local day.
#[tokio::test]
async fn agent_clock_sets_the_day() {
    let server = server(0).await;
    let dir = tempfile::tempdir().unwrap();
    let clock = Arc::new(ManualClock::new(NOON_UTC));
    clock.set_offset_secs(-13 * 3600);
    let cfg = AgentConfig {
        clock: clock.clone(),
        ..test_config(dir.path(), &server.origin())
    };
    let agent = within("start", Agent::start(cfg)).await.unwrap();
    assert_eq!(agent.budget().status().day, "2026-11-24");
}
