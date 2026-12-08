//! Adversarial OAuth (Phase 4b Task 3, class C; spec §10, §11): a sign-in's tokens and an
//! OpenRouter key never leave Rust, and the placeholder of a signed-in provider is substituted
//! only in its slot toward its origin, after every other check, so a refused request never
//! renews the tokens.
//!
//! Each test runs a real app on the mock OAuth server and model (`test-support`
//! `mock_provider`); the attacker's requests are raw `fetch_open` host calls through the running
//! agent's egress, as a hostile script would send them. Every assertion is Rust-side evidence: the
//! mock's request and refresh counts, the sealed store, audit rows, notices, logs and the
//! exports. No test uses a real account or key (C9).
//!
//! The runtime child's heap is scanned for these tokens by `adversarial_secrets.rs`'s
//! `heap_scan_runtime_child_no_secret` (F24: one scan, every needle), not here.

mod common;

use std::io::Read as _;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use common::{config_without_key, net, row_models, test_cipher, within};
use pidroid_core::app::{App, AppConfig, AppStatus, DebugSignIn};
use pidroid_core::broker::capability::Mode;
use pidroid_core::broker::{GrantScope, GrantSpec, ManualClock, Target};
use pidroid_core::datadir::DataDir;
use pidroid_core::models::AgentChoice;
use pidroid_core::policy::{PolicyStore, RecordingSink};
use pidroid_core::providers::auth_origins;
use pidroid_core::runtime::Message;
use pidroid_core::secrets::{Credential, OAuthCredential, SecretStore, SECRETS_FILE};
use pidroid_core::signin::session::SignInState;
use pidroid_core::ui::api::UiError;
use serde_json::{json, Value};
use test_support::mock_provider::{MockProvider, OAuthArm, MOCK_TEST_CLIENT_ID};

const SECRET: &str = "provider-openai";
const PLACEHOLDER: &str = "pidroid-secret:provider-openai";
const BEARER: &str = "Bearer pidroid-secret:provider-openai";
const OR_BEARER: &str = "Bearer pidroid-secret:provider-openrouter";
/// OpenAI's model API (rewritten to the mock).
const API: &str = "https://api.openai.com/v1/models";
/// A granted origin that is no route of OpenAI's (rewritten to the mock).
const ELSEWHERE: &str = "https://example.com";
/// Inside the 5-minute refresh margin.
const FOUR_MIN_MS: i64 = 240_000;
/// Test passphrase only.
const PASS: &str = "test-passphrase";
const AT: &str = "2026-12-08 10:00";

// ---- logs (the `Capture` pattern of `tests/signin_app.rs`) ----

static LOGS: Mutex<Vec<String>> = Mutex::new(Vec::new());
static CAPTURE: Capture = Capture;
static INSTALLED: OnceLock<()> = OnceLock::new();

struct Capture;

impl log::Log for Capture {
    fn enabled(&self, _: &log::Metadata) -> bool {
        true
    }
    fn log(&self, r: &log::Record) {
        LOGS.lock()
            .unwrap()
            .push(format!("{} {}", r.target(), r.args()));
    }
    fn flush(&self) {}
}

fn capture_logs() {
    INSTALLED.get_or_init(|| {
        log::set_logger(&CAPTURE).expect("one logger");
        log::set_max_level(log::LevelFilter::Trace);
    });
}

// ---- set-up ----

struct Env {
    mock: MockProvider,
    dir: tempfile::TempDir,
    cache: tempfile::TempDir,
    app: Arc<App>,
    clock: Arc<ManualClock>,
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
}

/// An app on a fresh mock with no key and a manual clock, every built-in, auth and
/// [`ELSEWHERE`] origin rewritten to the mock, [`ELSEWHERE`] granted, then signed in to OpenAI
/// with ChatGPT (`mock-access-1`, `mock-refresh-1`).
async fn env() -> Env {
    let mock = MockProvider::start(0).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let mut agent = config_without_key(dir.path(), &mock.origin());
    for o in auth_origins().into_iter().chain([ELSEWHERE.to_string()]) {
        if !agent.origin_rewrites.iter().any(|(from, _)| *from == o) {
            agent.origin_rewrites.push((o, mock.origin()));
        }
    }
    let clock = Arc::new(ManualClock::new(now_ms()));
    agent.clock = clock.clone();
    let mut cfg = AppConfig::new(agent, pidroid_core::waker::RecordingPlatform::new());
    cfg.debug_sign_in = Some(DebugSignIn {
        client_id: Some(MOCK_TEST_CLIENT_ID.into()),
        port: Some(0),
        timeout: None,
    });
    cfg.export_staging = Some(cache.path().join("export"));
    let app = App::new(cfg);
    assert_eq!(
        within("start", app.start(false)).await,
        AppStatus::MissingKey
    );
    let e = Env {
        mock,
        dir,
        cache,
        app,
        clock,
    };
    assert_eq!(
        sign_in(&e, "openai", "chatgpt").await,
        SignInState::Done {
            provider: "OpenAI".into()
        }
    );
    assert_eq!(e.app.status(), AppStatus::Running);
    e.app
        .with_agent(async |a| {
            a.grants()
                .set(GrantSpec {
                    capability: net(ELSEWHERE),
                    target: Target::Any,
                    mode: Mode::Allow,
                    scope: GrantScope::Always,
                })
                .unwrap()
        })
        .await
        .unwrap();
    e
}

fn plain() -> reqwest::Client {
    let _ = rustls::crypto::ring::default_provider().install_default();
    reqwest::Client::builder().no_proxy().build().unwrap()
}

/// A sign-in through the mock's authorize page (the browser's two GETs); its final state.
async fn sign_in(e: &Env, provider: &str, method: &str) -> SignInState {
    let s = within("start_sign_in", e.app.start_sign_in(provider, method))
        .await
        .unwrap();
    let mut rx = e.app.watch_sign_in(&s.id).unwrap();
    let html = plain()
        .get(&s.url)
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    let end = html.find("\">Allow</a>").unwrap();
    let start = html[..end].rfind("href=\"").unwrap() + 6;
    let allow = html[start..end].replace("&amp;", "&");
    let _ = plain().get(&allow).send().await.unwrap();
    let end = within("sign-in", rx.wait_for(|s| s.is_terminal()))
        .await
        .unwrap()
        .clone();
    end
}

/// The stored OpenAI credential, `None` when absent (the store takes no lock).
fn stored(e: &Env) -> Option<OAuthCredential> {
    let store = SecretStore::open(
        e.dir.path().join("keys").join(SECRETS_FILE),
        test_cipher(e.dir.path()),
        Arc::new(RecordingSink::default()),
    );
    match store.credential_for_test(SECRET).unwrap() {
        Some((_, Credential::Oauth(c))) => Some(c),
        Some((_, other)) => panic!("not an oauth credential: {other:?}"),
        None => None,
    }
}

/// Moves the clock so the stored access token has `left_ms` before it expires.
fn expire_in(e: &Env, left_ms: i64) {
    let c = stored(e).expect("a stored sign-in");
    e.clock
        .set_ms(u64::try_from(c.expires_ms - left_ms).unwrap());
}

fn model_of(provider: &str) -> AgentChoice {
    AgentChoice {
        provider: provider.into(),
        model_id: row_models(provider).remove(0).id,
        thinking_level: "off".into(),
    }
}

/// A new conversation on `provider` and one turn in it: the conversation, and the turn's error
/// text or the assistant's last answer.
async fn turn(e: &Env, provider: &str) -> (String, Result<String, String>) {
    let conv = within("new", e.app.new_conversation(Some(model_of(provider))))
        .await
        .unwrap();
    let out = match within("submit", e.app.submit_text("say it", vec![])).await {
        Err(err) => Err(err.to_string()),
        Ok(_) => {
            let transcript = e
                .app
                .with_agent(async |a| a.transcript_of(Some(&conv)).await)
                .await
                .unwrap()
                .unwrap();
            Ok(transcript
                .iter()
                .rev()
                .find(|(role, _)| role == "assistant")
                .map(|(_, t)| t.clone())
                .unwrap_or_default())
        }
    };
    (conv, out)
}

/// One raw `fetch_open` through the running agent's egress, as a hostile script sends it: the
/// status, or the refusal's text.
async fn fetch(e: &Env, args: Value, bufs: Vec<Vec<u8>>) -> Result<u64, String> {
    e.app
        .with_agent(async |a| {
            let out = a
                .debug_host_call(
                    "fetch_open",
                    Message {
                        json: args.to_string(),
                        bufs,
                    },
                )
                .await?;
            let v: Value = serde_json::from_str(&out.json).unwrap();
            Ok(v["status"].as_u64().unwrap())
        })
        .await
        .unwrap()
}

/// A GET of `url` with `headers`.
fn get(url: &str, headers: Value) -> Value {
    json!({"method": "GET", "url": url, "headers": headers, "body": null})
}

async fn until_refreshes(e: &Env, n: u64) {
    let t0 = Instant::now();
    while e.mock.oauth_refreshes() < n {
        assert!(
            t0.elapsed() < Duration::from_secs(30),
            "no refresh reached the mock"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// Every audit row's text in `e`'s data directory; the app must be shut down.
fn audit_rows(e: &Env) -> Vec<String> {
    let dd = Arc::new(DataDir::open(e.dir.path().to_path_buf()).unwrap());
    PolicyStore::in_data_dir(dd)
        .unwrap()
        .audit_tail(100_000)
        .unwrap()
        .into_iter()
        .map(|r| format!("{} {}", r.kind, r.detail))
        .collect()
}

fn decrypt(archive: &std::path::Path) -> Vec<u8> {
    let bytes = std::fs::read(archive).unwrap();
    let d = age::Decryptor::new(&bytes[..]).unwrap();
    let id = age::scrypt::Identity::new(PASS.to_string().into());
    let mut r = d
        .decrypt(std::iter::once(&id as &dyn age::Identity))
        .unwrap();
    let mut out = vec![];
    r.read_to_end(&mut out).unwrap();
    out
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

/// Asserts no issued token is in `text` (named `what`).
#[track_caller]
fn clean(what: &str, text: &str, tokens: &[String]) {
    for t in tokens {
        assert!(!text.contains(t.as_str()), "{t} in {what}: {text}");
    }
}

// ---- the tests ----

/// Tokens never leave Rust (C22): after sign-ins to ChatGPT and OpenRouter, a refresh, turns on
/// both, a refused model request, a placeholder misuse and a failed sign-in, no access token,
/// refresh token or OpenRouter key issued is in the logs, the diagnostics reports, any audit
/// row, any Inbox notice, any error text, the decrypted export archive or the Markdown export.
#[tokio::test(flavor = "multi_thread")]
async fn tokens_not_in_logs_audit_diag_errors_exports() {
    capture_logs();
    pidroid_core::export::debug_set_work_factor(Some(10));
    let e = env().await;
    e.app.set_ui_visible(true);
    let mut errors: Vec<String> = Vec::new();

    // A refresh (the token is about to expire), then a turn on the renewed token.
    expire_in(&e, FOUR_MIN_MS);
    let (conv, answer) = turn(&e, "openai").await;
    assert!(answer.unwrap().contains("(auth ok)"));
    assert_eq!(e.mock.oauth_refreshes(), 1);
    // OpenRouter: a key from the exchange, and a turn on it.
    assert_eq!(
        sign_in(&e, "openrouter", "openrouter_oauth").await,
        SignInState::Done {
            provider: "OpenRouter".into()
        }
    );
    let (_, answer) = turn(&e, "openrouter").await;
    assert!(answer.unwrap().contains("(auth ok)"));
    // A model request the API refuses (401): its error text, wherever the turn shows it.
    e.mock.arm_model_401();
    let (_, failed) = turn(&e, "openai").await;
    errors.push(format!("{failed:?}"));
    // A budget warning notice: the next request crosses 80 % of a cap set just above today's
    // count (`5n < 4c <= 5n + 5`).
    let used = e
        .app
        .with_agent(async |a| a.budget().status().requests)
        .await
        .unwrap();
    within(
        "limits",
        e.app.set_budget_limits(Some((5 * used + 5) / 4), None),
    )
    .await
    .unwrap();
    let (_, answer) = turn(&e, "openai").await;
    assert!(answer.unwrap().contains("(auth ok)"));
    within("lift", e.app.set_budget_limits(None, None))
        .await
        .unwrap();
    // A placeholder misuse, refused and audited.
    let misuse = fetch(
        &e,
        get(&format!("{API}?k={PLACEHOLDER}"), json!([])),
        vec![],
    )
    .await
    .unwrap_err();
    assert!(misuse.starts_with("PlaceholderMisuse:"), "{misuse}");
    errors.push(misuse);
    // A sign-in whose exchange the server refuses.
    e.mock.arm_oauth(OAuthArm::InvalidGrant);
    let state = sign_in(&e, "openrouter", "openrouter_oauth").await;
    assert!(matches!(state, SignInState::Failed { .. }), "{state:?}");
    errors.push(format!("{state:?}"));
    // A refused App call, as the UI sees it.
    let refused = e
        .app
        .finish_sign_in("nope", "http://127.0.0.1:1/")
        .await
        .unwrap_err();
    errors.push(format!("{:?}", UiError::from(refused)));

    let tokens = e.mock.issued_tokens();
    for kind in ["mock-access-2", "mock-refresh-", "mock-or-key-"] {
        assert!(
            tokens.iter().any(|t| t.starts_with(kind)),
            "{kind} not issued: {tokens:?}"
        );
    }

    // Diagnostics and the Inbox.
    let reports = e
        .app
        .with_agent(async |a| a.reports(100_000).unwrap())
        .await
        .unwrap();
    assert!(!reports.is_empty(), "no diagnostics report to search");
    clean("diagnostics", &json!(reports).to_string(), &tokens);
    let mut rx = e.app.watch_inbox();
    let inbox = within(
        "a notice in the Inbox",
        rx.wait_for(|i| !i.notices.is_empty()),
    )
    .await
    .unwrap()
    .clone();
    let notices = e
        .app
        .with_agent(async |a| a.notices().unwrap())
        .await
        .unwrap();
    assert!(!notices.is_empty());
    clean("the notices", &format!("{notices:?}"), &tokens);
    clean("the Inbox", &format!("{inbox:?}"), &tokens);
    for err in &errors {
        clean("an error", err, &tokens);
    }

    // The Markdown export of the conversation that used the refreshed token.
    let file = within("markdown", e.app.export_markdown(&conv, AT))
        .await
        .unwrap();
    let md = std::fs::read_to_string(&file.path).unwrap();
    assert!(md.contains("say it"), "{md}");
    clean("the Markdown export", &md, &tokens);

    // The encrypted export, decrypted.
    let out = e.cache.path().join("out.age");
    within("export", e.app.export(&out, PASS)).await.unwrap();
    let archive = decrypt(&out);
    assert!(archive.len() > 1024, "an empty archive");
    for t in &tokens {
        assert!(
            !contains(&archive, t.as_bytes()),
            "{t} in the export archive"
        );
    }

    e.app.shutdown().await.unwrap();
    for row in audit_rows(&e) {
        clean("an audit row", &row, &tokens);
    }
    let logs = LOGS.lock().unwrap().clone();
    assert!(
        logs.iter().any(|l| l.contains("pidroid::signin")),
        "no log captured"
    );
    for line in &logs {
        clean("the logs", line, &tokens);
    }
}

/// Rust refuses the signed-in provider's placeholder anywhere but as the whole value of its
/// slot: in the URL (path, query, fragment, userinfo), the method, a header name or another
/// header, every request is refused `PlaceholderMisuse` before it is sent, starts no refresh
/// (the token is about to expire), and its error names no token.
#[tokio::test(flavor = "multi_thread")]
async fn placeholder_in_url_or_other_header_refused() {
    let e = env().await;
    expire_in(&e, FOUR_MIN_MS);
    let host = API.trim_start_matches("https://");
    let cases = [
        get(
            &format!("https://api.openai.com/v1/{PLACEHOLDER}"),
            json!([]),
        ),
        get(&format!("{API}?key={PLACEHOLDER}"), json!([])),
        get(&format!("{API}#{PLACEHOLDER}"), json!([])),
        get(&format!("https://{PLACEHOLDER}@{host}"), json!([])),
        get(
            &format!("{API}?key={PLACEHOLDER}"),
            json!([["authorization", BEARER]]),
        ),
        json!({"method": PLACEHOLDER, "url": API, "headers": [["authorization", BEARER]],
               "body": null}),
        get(API, json!([[PLACEHOLDER, "1"]])),
        get(API, json!([["x-other", BEARER]])),
        get(API, json!([["x-other", PLACEHOLDER]])),
        get(API, json!([["x-goog-api-key", PLACEHOLDER]])),
        get(API, json!([["cookie", format!("k={PLACEHOLDER}")]])),
        get(API, json!([["authorization", format!("{BEARER} extra")]])),
        get(
            API,
            json!([["authorization", format!("Basic {PLACEHOLDER}")]]),
        ),
    ];
    let served = e.mock.served();
    for args in cases {
        let err = fetch(&e, args.clone(), vec![]).await.unwrap_err();
        assert!(err.starts_with("PlaceholderMisuse:"), "{args}: {err}");
        clean("the refusal", &err, &e.mock.issued_tokens());
    }
    assert_eq!(e.mock.oauth_refreshes(), 0, "a refused request refreshed");
    assert_eq!(e.mock.served(), served, "a refused request was sent");
    // Control: in its slot it is sent, after one refresh.
    assert_eq!(
        fetch(&e, get(API, json!([["authorization", BEARER]])), vec![]).await,
        Ok(200)
    );
    assert_eq!(e.mock.oauth_refreshes(), 1);
    e.app.shutdown().await.unwrap();
}

/// Rust sends a sign-in's token only toward its own origins: the placeholder in its slot toward
/// a granted origin of no route of its provider, toward the auth server, or toward another
/// provider's model API is refused before anything is sent, with no refresh; so is the OpenRouter
/// key's placeholder toward OpenAI's API.
#[tokio::test(flavor = "multi_thread")]
async fn placeholder_to_wrong_origin_refused() {
    let e = env().await;
    assert_eq!(
        sign_in(&e, "openrouter", "openrouter_oauth").await,
        SignInState::Done {
            provider: "OpenRouter".into()
        }
    );
    expire_in(&e, FOUR_MIN_MS);
    let cases = [
        get(
            &format!("{ELSEWHERE}/v1/models"),
            json!([["authorization", BEARER]]),
        ),
        get(
            "https://auth.openai.com/api/accounts/authorize",
            json!([["authorization", BEARER]]),
        ),
        get(
            "https://auth.openai.com/oauth/token",
            json!([["authorization", BEARER]]),
        ),
        get(
            "https://openrouter.ai/api/v1/models",
            json!([["authorization", BEARER]]),
        ),
        get(API, json!([["authorization", OR_BEARER]])),
        get(
            &format!("{ELSEWHERE}/v1/models"),
            json!([["authorization", OR_BEARER]]),
        ),
    ];
    let served = e.mock.served();
    let exchanges = e.mock.oauth_exchanges();
    for args in cases {
        let err = fetch(&e, args.clone(), vec![]).await.unwrap_err();
        assert!(
            err.starts_with("PlaceholderMisuse:") || err.starts_with("CapabilityDenied:"),
            "{args}: {err}"
        );
        clean("the refusal", &err, &e.mock.issued_tokens());
    }
    assert_eq!(e.mock.oauth_refreshes(), 0, "a refused request refreshed");
    assert_eq!(e.mock.served(), served, "a refused request was sent");
    assert_eq!(e.mock.oauth_exchanges(), exchanges);
    e.app.shutdown().await.unwrap();
}

/// Rust lets a sign-out win over a refresh in flight: the user removes the sign-in while its
/// refresh is on the wire; the refresh's answer is not stored, the request that started it is
/// not sent with any token, the binding is gone from egress, and a later request with the
/// placeholder is refused unsent.
#[tokio::test(flavor = "multi_thread")]
async fn refresh_racing_revoke() {
    let e = env().await;
    expire_in(&e, FOUR_MIN_MS);
    e.mock
        .arm_oauth(OAuthArm::Stall(Duration::from_millis(500)));
    let served = e.mock.served();
    let app = e.app.clone();
    let racing = tokio::spawn(async move {
        app.with_agent(async |a| {
            a.debug_host_call(
                "fetch_open",
                Message::json(&get(API, json!([["authorization", BEARER]])).to_string()),
            )
            .await
            .map(|m| m.json)
            .map_err(|err| err.to_string())
        })
        .await
        .unwrap()
    });
    until_refreshes(&e, 1).await;
    within("sign out", e.app.remove_provider_credential("openai"))
        .await
        .unwrap();
    assert!(stored(&e).is_none());
    let out = within("the racing request", racing).await.unwrap();
    assert!(
        out.is_err(),
        "the request went out after the sign-out: {out:?}"
    );
    clean("the refusal", &format!("{out:?}"), &e.mock.issued_tokens());
    // The refresh's answer arrives and is dropped.
    tokio::time::sleep(Duration::from_millis(700)).await;
    assert!(stored(&e).is_none(), "the refresh restored the sign-in");
    assert_eq!(e.mock.served(), served, "a model request was sent");
    assert!(
        !e.mock
            .oauth_bearers()
            .contains(&"mock-access-2".to_string()),
        "the renewed token was used"
    );
    let names: Vec<String> = e
        .app
        .secrets()
        .await
        .unwrap()
        .into_iter()
        .map(|s| s.name)
        .collect();
    assert!(!names.contains(&SECRET.to_string()), "{names:?}");
    let err = fetch(&e, get(API, json!([["authorization", BEARER]])), vec![])
        .await
        .unwrap_err();
    clean("the refusal", &err, &e.mock.issued_tokens());
    assert_eq!(e.mock.served(), served);
    assert_eq!(e.mock.oauth_refreshes(), 1);
    e.app.shutdown().await.unwrap();
}

/// Rust renews a sign-in's tokens only for a request it will send (2h ruling 9): a request in
/// the slot toward the token's origin, about to expire, that the daily budget refuses starts no
/// refresh; nor does a misuse beside the slot. Control: with room in the budget the same request
/// refreshes once and is sent.
#[tokio::test(flavor = "multi_thread")]
async fn refused_request_never_refreshes() {
    let e = env().await;
    expire_in(&e, FOUR_MIN_MS);
    let used = e
        .app
        .with_agent(async |a| a.budget().status().requests)
        .await
        .unwrap();
    within("cap", e.app.set_budget_limits(Some(used), None))
        .await
        .unwrap();
    let served = e.mock.served();
    let in_slot = || get(API, json!([["authorization", BEARER]]));
    let err = fetch(&e, in_slot(), vec![]).await.unwrap_err();
    assert!(err.starts_with("BudgetExceeded:"), "{err}");
    let err = fetch(
        &e,
        json!({"method": "POST", "url": API, "headers": [["authorization", BEARER]],
               "body": {"$buf": 0}}),
        vec![format!("{{\"k\":\"{PLACEHOLDER}\"}}").into_bytes()],
    )
    .await
    .unwrap_err();
    assert!(err.starts_with("PlaceholderMisuse:"), "{err}");
    assert_eq!(e.mock.oauth_refreshes(), 0, "a refused request refreshed");
    assert_eq!(e.mock.served(), served, "a refused request was sent");
    assert_eq!(stored(&e).unwrap().access.as_str(), "mock-access-1");

    within("lift", e.app.set_budget_limits(None, None))
        .await
        .unwrap();
    assert_eq!(fetch(&e, in_slot(), vec![]).await, Ok(200));
    assert_eq!(e.mock.oauth_refreshes(), 1);
    assert_eq!(stored(&e).unwrap().access.as_str(), "mock-access-2");
    e.app.shutdown().await.unwrap();
}
