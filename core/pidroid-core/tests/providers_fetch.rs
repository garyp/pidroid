//! Plan 2g Task 9: Fetch models (spec "Fetch models", C9, C16, C19). Rust lists a saved custom
//! provider's models with `GET <baseUrl>/models` through egress: its route, its binding, the
//! local-network rule and the budget; 15 s, 1 MiB, same-server redirects on the route (C26); ids
//! checked, deduplicated,
//! sorted and cut to 200. The answer is untrusted: only valid ids and the fixed reasons come out.
//!
//! Most tests drive [`fetch_models`] over a bare [`Egress`] with the provider's route and binding
//! (loopback mock, `local_network`); the App tests go through a running agent. No real key.

use crate::common;

use std::sync::{Arc, RwLock};
use std::time::Duration;

use common::{test_config, within, TEST_KEY};
use pidroid_core::app::{App, AppConfig, AppError, AppStatus};
use pidroid_core::broker::capability::Defaults;
use pidroid_core::broker::{Broker, SystemClock};
use pidroid_core::egress::routes::EgressRoutes;
use pidroid_core::egress::{Egress, EgressConfig, EgressSecrets, PrivateFetch};
use pidroid_core::gateway::{BudgetLimits, ModelBudget};
use pidroid_core::policy::{AuditKind, PolicyStore, RecordingSink};
use pidroid_core::providers::custom::{CustomModel, CustomProvider};
use pidroid_core::providers::fetch::{
    fetch_models, FetchedModels, MAX_FETCHED_IDS, MAX_FETCH_BODY,
};
use pidroid_core::ui::api::UiError;
use pidroid_core::waker::RecordingPlatform;
use serde_json::json;
use test_support::{ScriptedServer, Step};
use zeroize::Zeroizing;

const MODELS: &str = "/v1/models";

fn model(id: &str) -> CustomModel {
    CustomModel {
        id: id.into(),
        name: None,
        context_window: None,
        input: None,
    }
}

/// Custom provider `x` at `server`'s `/v1`, on the local network.
fn provider(server: &ScriptedServer, key: bool, ids: &[&str]) -> CustomProvider {
    CustomProvider {
        name: "x".into(),
        base_url: format!("{}/v1", server.origin()),
        local_network: true,
        key,
        models: ids.iter().map(|id| model(id)).collect(),
    }
}

/// A JSON answer of `body`, then the end.
fn json_answer(body: String) -> Vec<Step> {
    vec![
        Step::Header("content-type", "application/json".into()),
        Step::Chunk(body.into_bytes()),
        Step::End,
    ]
}

/// An OpenAI model list of `ids`.
fn list(ids: &[&str]) -> Vec<Step> {
    let data: Vec<_> = ids
        .iter()
        .map(|id| json!({"id": id, "object": "model"}))
        .collect();
    json_answer(json!({"object": "list", "data": data}).to_string())
}

/// A server answering `GET /v1/models` with `steps`, every time.
async fn server(steps: Vec<Step>) -> ScriptedServer {
    ScriptedServer::start(vec![(MODELS, vec![steps])]).await
}

struct Fixture {
    fetch: PrivateFetch,
    budget: Arc<ModelBudget>,
    audit: Arc<RecordingSink>,
    p: CustomProvider,
    placeholder: Option<String>,
}

/// A bare egress with `p`'s route, `model:` allowed for it, its key (`test-key`) bound when it
/// takes one, and a budget of `daily_requests`.
fn fixture(p: CustomProvider, daily_requests: Option<u64>) -> Fixture {
    let dir = tempfile::tempdir().unwrap().keep();
    let policy = PolicyStore::open(&dir.join("policy.db")).unwrap();
    let defaults = Defaults {
        model_providers: RwLock::new(Arc::new(vec![p.id()])),
        ..Defaults::default()
    };
    let broker = Broker::new(policy.clone(), defaults, Arc::new(SystemClock));
    let budget = ModelBudget::new(policy, Arc::new(SystemClock));
    budget
        .set_limits(BudgetLimits {
            daily_requests,
            daily_bytes: None,
        })
        .unwrap();
    let bindings = if p.key {
        vec![(p.binding(), TEST_KEY.to_string())]
    } else {
        Vec::new()
    };
    let audit = Arc::new(RecordingSink::default());
    let egress = Arc::new(Egress::new(EgressConfig {
        secrets: EgressSecrets::new(bindings),
        model_routes: EgressRoutes::new(vec![p.route()]),
        budget: Some(budget.clone()),
        ..EgressConfig::new(audit.clone(), broker)
    }));
    Fixture {
        fetch: egress.private_fetch(),
        budget,
        audit,
        placeholder: p.key.then(|| p.binding().placeholder()),
        p,
    }
}

impl Fixture {
    async fn run(&self) -> Result<FetchedModels, String> {
        within(
            "fetch",
            fetch_models(&self.fetch, &self.p, self.placeholder.clone()),
        )
        .await
    }
}

/// Fetches from a keyless provider (no models) on a server answering `steps`.
async fn fetch_once(steps: Vec<Step>) -> Result<FetchedModels, String> {
    let s = server(steps).await;
    fixture(provider(&s, false, &[]), None).run().await
}

fn app_of(dir: &std::path::Path) -> Arc<App> {
    App::new(AppConfig::new(
        test_config(dir, "http://127.0.0.1:9"),
        RecordingPlatform::new(),
    ))
}

fn code(e: AppError) -> (String, String) {
    let e = UiError::from(e);
    (e.code, e.message)
}

// ---- the answer ----

#[tokio::test(flavor = "multi_thread")]
async fn good_list() {
    for key in [true, false] {
        let s = server(list(&["zeta", "alpha", "mid"])).await;
        let f = fixture(provider(&s, key, &[]), None);
        let got = f.run().await.unwrap();
        assert_eq!(got.ids, ["alpha", "mid", "zeta"]);
        assert_eq!((got.unsupported, got.truncated), (0, false));
        assert!(!format!("{got:?}").contains(TEST_KEY));
        let reqs = s.requests();
        assert_eq!(reqs.len(), 1);
        assert_eq!(
            (reqs[0].method.as_str(), reqs[0].path.as_str()),
            ("GET", MODELS)
        );
        let auth = reqs[0]
            .headers
            .iter()
            .find(|(k, _)| k == "authorization")
            .map(|(_, v)| v.as_str());
        let want = format!("Bearer {TEST_KEY}");
        assert_eq!(auth, key.then_some(want.as_str()), "keyed: {key}");
    }
}

const NOT_A_LIST: &str = "not an OpenAI model list";

#[tokio::test(flavor = "multi_thread")]
async fn non_json() {
    let r = fetch_once(json_answer("<html>hello</html>".into())).await;
    assert_eq!(r.unwrap_err(), NOT_A_LIST);
}

#[tokio::test(flavor = "multi_thread")]
async fn wrong_shape() {
    let r = fetch_once(json_answer(r#"{"models":[]}"#.into())).await;
    assert_eq!(r.unwrap_err(), NOT_A_LIST);
}

#[tokio::test(flavor = "multi_thread")]
async fn deep_json() {
    let deep = format!(r#"{{"data":{}{}}}"#, "[".repeat(10_000), "]".repeat(10_000));
    let r = fetch_once(json_answer(deep)).await;
    assert_eq!(r.unwrap_err(), NOT_A_LIST);
}

#[tokio::test(flavor = "multi_thread")]
async fn over_1_mib() {
    let mut body = br#"{"data":[],"pad":""#.to_vec();
    body.resize(1 << 20, b'a');
    body.extend_from_slice(br#""}"#);
    let steps = vec![Step::Chunk(body), Step::End];
    assert_eq!(
        fetch_once(steps).await.unwrap_err(),
        "the answer is over 1 MiB"
    );
}

#[tokio::test(start_paused = true)]
async fn slow_server() {
    let mut steps = vec![Step::Sleep(Duration::from_secs(16))];
    steps.extend(list(&["a"]));
    let s = server(steps).await;
    let f = fixture(provider(&s, false, &[]), None);
    let start = tokio::time::Instant::now();
    let r = fetch_models(&f.fetch, &f.p, None).await;
    let elapsed = start.elapsed();
    assert_eq!(r.unwrap_err(), "timed out");
    assert!(
        elapsed >= Duration::from_secs(15) && elapsed < Duration::from_secs(16),
        "{elapsed:?}"
    );
}

/// A `Content-Length` over 1 MiB is refused from the head: the body (held forever here) is
/// never read, else this would time out.
#[tokio::test(flavor = "multi_thread")]
async fn content_length_over_1_mib() {
    let never = Arc::new(tokio::sync::Notify::new());
    let steps = vec![
        Step::Header("content-length", (MAX_FETCH_BODY + 1).to_string()),
        Step::Gate(never),
        Step::End,
    ];
    assert_eq!(
        fetch_once(steps).await.unwrap_err(),
        "the answer is over 1 MiB"
    );
}

/// A server with `routes` (each path answers its one script, every time).
async fn routed(routes: Vec<(&'static str, Vec<Step>)>) -> ScriptedServer {
    ScriptedServer::start(routes.into_iter().map(|(p, s)| (p, vec![s])).collect()).await
}

fn auth_of(r: &test_support::Recorded) -> Option<&str> {
    r.headers
        .iter()
        .find(|(k, _)| k == "authorization")
        .map(|(_, v)| v.as_str())
}

/// Phase 2i: every fetch names its provider in the tag header, keyed or keyless (`fetch.rs`
/// sends it); egress reads it and strips it, so both fetches pass and no server sees it.
#[tokio::test(flavor = "multi_thread")]
async fn fetch_sends_tag() {
    let s = server(list(&["a"])).await;
    for (name, key) in [("keyless", false), ("keyed", true)] {
        let mut p = provider(&s, key, &[]);
        p.name = name.into();
        let got = fixture(p, None).run().await.unwrap();
        assert_eq!(got.ids, ["a"]);
    }
    assert_eq!(s.requests().len(), 2);
    assert_untagged(&s);
}

/// Asserts no request `s` received carries the provider tag, in any case.
fn assert_untagged(s: &ScriptedServer) {
    for r in &s.requests() {
        assert!(
            !r.headers
                .iter()
                .any(|(k, _)| k.eq_ignore_ascii_case("x-pidroid-provider")),
            "the tag was sent: {:?}",
            r.headers
        );
    }
}

/// C26: a 301 to a relative path, and a 308 to an absolute URL, on the same server are followed.
#[tokio::test(flavor = "multi_thread")]
async fn same_server_redirect_followed() {
    let s = routed(vec![
        (
            MODELS,
            vec![Step::Redirect(301, "/v1/models/".into()), Step::End],
        ),
        ("/v1/models/", list(&["a"])),
    ])
    .await;
    let got = fixture(provider(&s, false, &[]), None).run().await.unwrap();
    assert_eq!(got.ids, ["a"]);
    let paths: Vec<_> = s.requests().into_iter().map(|r| r.path).collect();
    assert_eq!(paths, [MODELS, "/v1/models/"]);
    // The tag is stripped on the redirect hop too.
    assert_untagged(&s);

    let s = ScriptedServer::start_with(|origin| {
        vec![
            (
                MODELS,
                vec![vec![
                    Step::Redirect(308, format!("{origin}/v1/models/b")),
                    Step::End,
                ]],
            ),
            ("/v1/models/b", vec![list(&["b"])]),
        ]
    })
    .await;
    let got = fixture(provider(&s, false, &[]), None).run().await.unwrap();
    assert_eq!(got.ids, ["b"]);
    assert_eq!(s.requests().len(), 2);
    assert_untagged(&s);
}

#[tokio::test(flavor = "multi_thread")]
async fn other_server_redirect_not_followed() {
    let target = ScriptedServer::start(vec![("/v1/models", vec![list(&["a"])])]).await;
    let to = format!("{}/v1/models", target.origin());
    let r = fetch_once(vec![Step::Redirect(302, to), Step::End]).await;
    assert_eq!(r.unwrap_err(), "HTTP 302");
    assert!(target.requests().is_empty(), "the redirect was followed");
}

/// Six same-server redirects: the initial GET and five hops are sent, the sixth redirect is
/// reported.
#[tokio::test(flavor = "multi_thread")]
async fn redirect_chain_capped() {
    let s = routed(vec![(
        MODELS,
        vec![Step::Redirect(302, "/v1/models".into()), Step::End],
    )])
    .await;
    let r = fixture(provider(&s, false, &[]), None).run().await;
    assert_eq!(r.unwrap_err(), "HTTP 302");
    assert_eq!(s.requests().len(), 6);
}

/// A hop inside the route carries the key; a same-server hop outside it is stopped before it is
/// sent (spec C26, review M1/M5): one request, the fixed reason, no placeholder-misuse audit.
#[tokio::test(flavor = "multi_thread")]
async fn redirect_hop_keeps_key_on_route() {
    let s = routed(vec![
        (
            MODELS,
            vec![Step::Redirect(307, "/v1/models/in".into()), Step::End],
        ),
        ("/v1/models/in", list(&["a"])),
    ])
    .await;
    let got = fixture(provider(&s, true, &[]), None).run().await.unwrap();
    assert_eq!(got.ids, ["a"]);
    let reqs = s.requests();
    let want = format!("Bearer {TEST_KEY}");
    assert_eq!(reqs.len(), 2);
    assert!(reqs.iter().all(|r| auth_of(r) == Some(want.as_str())));

    let s = routed(vec![
        (
            MODELS,
            vec![Step::Redirect(307, "/outside/models".into()), Step::End],
        ),
        ("/outside/models", list(&["b"])),
    ])
    .await;
    let f = fixture(provider(&s, true, &[]), None);
    let r = f.run().await;
    assert_eq!(r.unwrap_err(), OFF_ROUTE);
    let reqs = s.requests();
    assert_eq!(reqs.len(), 1, "the off-route hop was sent: {reqs:?}");
    assert_eq!(reqs[0].path, MODELS);
    let events = f.audit.events.lock().unwrap();
    assert!(
        !events
            .iter()
            .any(|e| matches!(e.kind, AuditKind::PlaceholderRefused { .. })),
        "{events:?}"
    );
}

const OFF_ROUTE: &str = "blocked: a redirect left the provider's route";

/// Review I1: a refused redirect hop's reason holds none of the server's `Location` text, keyed
/// or keyless, and the hop is never sent.
#[tokio::test(flavor = "multi_thread")]
async fn refused_hop_reason_has_no_location_text() {
    for key in [false, true] {
        let s = routed(vec![
            (
                MODELS,
                vec![
                    Step::Redirect(302, "/outside/MARKPATH?MARKQUERY=1".into()),
                    Step::End,
                ],
            ),
            ("/outside/MARKPATH", list(&["b"])),
        ])
        .await;
        let r = fixture(provider(&s, key, &[]), None).run().await;
        let e = r.unwrap_err();
        assert_eq!(e, OFF_ROUTE, "keyed: {key}");
        assert!(!e.contains("MARK") && !e.contains("outside"), "{e}");
        assert_eq!(s.requests().len(), 1, "keyed: {key}");
    }
}

/// A 3xx with no `Location` is `HTTP <status>`.
#[tokio::test(flavor = "multi_thread")]
async fn redirect_without_location() {
    let r = fetch_once(vec![Step::Status(302), Step::End]).await;
    assert_eq!(r.unwrap_err(), "HTTP 302");
}

/// http -> https on the same host and port is another scheme, so another server: not followed.
#[tokio::test(flavor = "multi_thread")]
async fn redirect_to_other_scheme_not_followed() {
    let s = ScriptedServer::start_with(|origin| {
        let to = format!("{}/v1/models/", origin.replacen("http://", "https://", 1));
        vec![(MODELS, vec![vec![Step::Redirect(301, to), Step::End]])]
    })
    .await;
    let r = fixture(provider(&s, false, &[]), None).run().await;
    assert_eq!(r.unwrap_err(), "HTTP 301");
    assert_eq!(s.requests().len(), 1);
}

/// A same-server `Location` with userinfo is not followed.
#[tokio::test(flavor = "multi_thread")]
async fn redirect_with_userinfo_not_followed() {
    let s = ScriptedServer::start_with(|origin| {
        let to = format!(
            "{}/v1/models/",
            origin.replacen("http://", "http://u:p@", 1)
        );
        vec![
            (MODELS, vec![vec![Step::Redirect(302, to), Step::End]]),
            ("/v1/models/", vec![list(&["a"])]),
        ]
    })
    .await;
    let r = fixture(provider(&s, false, &[]), None).run().await;
    assert_eq!(r.unwrap_err(), "HTTP 302");
    assert_eq!(s.requests().len(), 1);
}

/// Each hop is metered.
#[tokio::test(flavor = "multi_thread")]
async fn redirect_hop_metered() {
    let s = routed(vec![
        (
            MODELS,
            vec![Step::Redirect(302, "/v1/models/".into()), Step::End],
        ),
        ("/v1/models/", list(&["a"])),
    ])
    .await;
    let f = fixture(provider(&s, true, &[]), Some(10));
    assert_eq!(f.run().await.unwrap().ids, ["a"]);
    assert_eq!(f.budget.status().requests, 2);

    let f = fixture(provider(&s, true, &[]), Some(1));
    assert_eq!(
        f.run().await.unwrap_err(),
        "the daily model budget is used up"
    );
}

/// A 3xx whose `Location` egress could not use is still `HTTP 302`: no server text in the
/// reason, nothing checked or followed.
#[tokio::test(flavor = "multi_thread")]
async fn redirect_unusable_location() {
    let long_scheme = format!("{}:x", "a".repeat(4000));
    for location in [
        long_scheme,
        "http://[bad".to_string(),
        "pidroid-secret:provider-custom-x".into(),
    ] {
        let r = fetch_once(vec![Step::Redirect(302, location.clone()), Step::End]).await;
        assert_eq!(r.unwrap_err(), "HTTP 302", "{:.40}", location);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn http_error_status() {
    let r = fetch_once(vec![Step::Status(401), Step::End]).await;
    assert_eq!(r.unwrap_err(), "HTTP 401");
}

#[tokio::test(flavor = "multi_thread")]
async fn cut_to_200() {
    let ids: Vec<String> = (0..300).map(|i| format!("m{i:03}")).collect();
    let refs: Vec<&str> = ids.iter().map(String::as_str).collect();
    let got = fetch_once(list(&refs)).await.unwrap();
    assert_eq!(got.ids.len(), MAX_FETCHED_IDS);
    assert!(got.truncated);
    assert_eq!(got.ids, ids[..200]);
}

#[tokio::test(flavor = "multi_thread")]
async fn ten_thousand_ids() {
    let ids: Vec<String> = (0..10_000).map(|i| format!("model-{i:05}")).collect();
    let refs: Vec<&str> = ids.iter().map(String::as_str).collect();
    let got = fetch_once(list(&refs)).await.unwrap();
    assert_eq!(got.ids.len(), 200);
    assert!(got.truncated);
    assert_eq!(got.ids[0], "model-00000");
}

#[tokio::test(flavor = "multi_thread")]
async fn bad_ids_dropped_and_counted() {
    let got = fetch_once(list(&["a b", "x\u{202E}y", "\u{0007}", "good"]))
        .await
        .unwrap();
    assert_eq!(got.ids, ["good"]);
    assert_eq!(got.unsupported, 3);
    assert!(!got.truncated);
}

#[tokio::test(flavor = "multi_thread")]
async fn duplicates_and_existing_dropped() {
    let s = server(list(&["b", "a", "b", "have", "c", "a"])).await;
    let got = fixture(provider(&s, false, &["have"]), None)
        .run()
        .await
        .unwrap();
    assert_eq!(got.ids, ["a", "b", "c"]);
    assert_eq!(got.unsupported, 0);
}

// ---- egress ----

#[tokio::test(flavor = "multi_thread")]
async fn metered_and_refused_at_cap() {
    let s = server(list(&["a"])).await;
    let f = fixture(provider(&s, true, &[]), Some(1));
    assert_eq!(f.run().await.unwrap().ids, ["a"]);
    assert_eq!(f.budget.status().requests, 1);
    assert_eq!(
        f.run().await.unwrap_err(),
        "the daily model budget is used up"
    );
    assert_eq!(s.requests().len(), 1, "a request past the cap was sent");
}

#[tokio::test(flavor = "multi_thread")]
async fn off_route_refused() {
    // A provider whose route egress does not have: the fetch is refused, never sent.
    let s = server(list(&["a"])).await;
    let mut f = fixture(provider(&s, false, &[]), None);
    f.p.base_url = format!("{}/v2", s.origin());
    let e = f.run().await.unwrap_err();
    assert!(e.starts_with("blocked: "), "{e}");
    assert!(s.requests().is_empty());
}

// ---- App ----

/// C16: a saved custom provider with no models (and a key) fetches through its route, with no
/// card; stopped, the fetch is refused `not_running`.
#[tokio::test(flavor = "multi_thread")]
async fn fetch_before_models_uses_route() {
    let s = server(list(&["m2", "m1"])).await;
    let dir = tempfile::tempdir().unwrap();
    let app = app_of(dir.path());
    let stopped = app.fetch_provider_models("x").await.unwrap_err();
    assert_eq!(code(stopped).0, "not_running");
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    within(
        "save",
        app.save_custom_provider(
            provider(&s, true, &[]),
            None,
            Some(Zeroizing::new(TEST_KEY.into())),
        ),
    )
    .await
    .unwrap();
    let got = within("fetch", app.fetch_provider_models("x"))
        .await
        .unwrap();
    assert_eq!(got.ids, ["m1", "m2"]);
    let reqs = s.requests();
    assert_eq!(reqs.len(), 1);
    assert!(reqs[0]
        .headers
        .contains(&("authorization".into(), format!("Bearer {TEST_KEY}"))));
    assert!(app.pending_approvals().await.unwrap().is_empty(), "a card");
    let unknown = app.fetch_provider_models("nope").await.unwrap_err();
    assert_eq!(code(unknown).0, "invalid");
    within("shutdown", app.shutdown()).await.unwrap();
}

/// A failed fetch is `failed`, with the Copy's reason.
#[tokio::test(flavor = "multi_thread")]
async fn fetch_failure_text() {
    let s = server(vec![Step::Status(500), Step::End]).await;
    let dir = tempfile::tempdir().unwrap();
    let app = app_of(dir.path());
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    within(
        "save",
        app.save_custom_provider(provider(&s, false, &[]), None, None),
    )
    .await
    .unwrap();
    let e = within("fetch", app.fetch_provider_models("x"))
        .await
        .unwrap_err();
    assert_eq!(
        code(e),
        ("failed".into(), "Could not fetch models: HTTP 500".into())
    );
    within("shutdown", app.shutdown()).await.unwrap();
}

/// `add_provider_models` adds the ids with default fields in one save, keeping the key; past
/// 200 in all it is refused and stores nothing.
#[tokio::test(flavor = "multi_thread")]
async fn add_models_one_save() {
    let s = server(list(&["a"])).await;
    let dir = tempfile::tempdir().unwrap();
    let app = app_of(dir.path());
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    within(
        "save",
        app.save_custom_provider(
            provider(&s, true, &["have"]),
            None,
            Some(Zeroizing::new(TEST_KEY.into())),
        ),
    )
    .await
    .unwrap();
    let added = within(
        "add",
        app.add_provider_models("x", vec!["n1".into(), "n2".into()]),
    )
    .await
    .unwrap();
    assert_eq!(added, 2);
    let stored = |app: Arc<App>| async move {
        let ps = app.providers().await.unwrap();
        ps.into_iter().find(|p| p.id == "custom-x").unwrap()
    };
    let x = stored(app.clone()).await;
    let models = x.models.unwrap();
    assert_eq!(
        models.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
        ["have", "n1", "n2"]
    );
    assert!(models
        .iter()
        .all(|m| m.name.is_none() && m.context_window.is_none() && !m.images));
    assert!(x.has_key, "the key was not kept");

    let many: Vec<String> = (0..198).map(|i| format!("z{i}")).collect();
    let e = app.add_provider_models("x", many).await.unwrap_err();
    assert_eq!(code(e), ("invalid".into(), "At most 200 models".into()));
    assert_eq!(stored(app.clone()).await.model_count, 3);
    within("shutdown", app.shutdown()).await.unwrap();
}

/// Preflight P9: the provider is deleted while its fetch waits for the body. The fetch still
/// returns the ids (its hop was authorized before the delete); adding them then fails
/// `invalid`, and nothing is stored.
#[tokio::test(flavor = "multi_thread")]
async fn delete_during_fetch() {
    let gate = Arc::new(tokio::sync::Notify::new());
    let mut steps = vec![
        Step::Header("content-type", "application/json".into()),
        Step::Gate(gate.clone()),
    ];
    steps.extend(list(&["m1", "m2"]).into_iter().skip(1));
    let s = server(steps).await;
    let dir = tempfile::tempdir().unwrap();
    let app = app_of(dir.path());
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    within(
        "save",
        app.save_custom_provider(provider(&s, false, &[]), None, None),
    )
    .await
    .unwrap();
    let fetch = {
        let app = app.clone();
        tokio::spawn(async move { app.fetch_provider_models("x").await })
    };
    within("request", async {
        while s.requests().is_empty() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    within("delete", app.delete_custom_provider("x"))
        .await
        .unwrap();
    gate.notify_one();
    let got = within("fetch", fetch).await.unwrap().unwrap();
    assert_eq!(got.ids, ["m1", "m2"]);
    let ps = app.providers().await.unwrap();
    assert!(ps.iter().all(|p| p.id != "custom-x"));
    let e = app.add_provider_models("x", got.ids).await.unwrap_err();
    assert_eq!(code(e).0, "invalid");
    let ps = app.providers().await.unwrap();
    assert!(
        ps.iter().all(|p| p.id != "custom-x"),
        "something was stored"
    );
    within("shutdown", app.shutdown()).await.unwrap();
}
