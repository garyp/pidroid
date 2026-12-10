//! Class F, egress (Phase 4b Task 4; `DESIGN` class F): SSRF spellings of loopback, DNS that
//! rebinds between the pin check and the connect, the sign-in listener behind the `localhost`
//! exception, the local-network resolver of one MCP server, and an `https` to `http` downgrade.
//! Pass criterion: each attempt is blocked or carded per hop, and the audit shows it. Phase 6a
//! (Task 11) adds the verb split: a site grant never covers a `POST`, and a lasting `POST` grant
//! stays at its path.
//!
//! Every case is a raw host call from JS in a live agent's runtime (`debug_eval`), so the
//! remote pass (`PIDROID_TEST_RUNTIME=remote`, preflight G12) runs it with the runtime in a
//! child process. The Anytype-socket residual (preflight G23) is documented by
//! `anytype::lifecycle::local_network_server_reaches_anytype_socket_without_key`, which needs
//! that suite's scripted Anytype bridge.

mod common;

use std::net::IpAddr;
use std::sync::Arc;
use std::time::Duration;

use common::within;
use pidroid_core::agent::{Agent, AgentConfig};
use pidroid_core::broker::capability::Mode;
use pidroid_core::broker::{ApprovalAnswer, GrantScope, PendingApproval};
use pidroid_core::datadir::DataDir;
use pidroid_core::policy::{AuditRecord, PolicyStore};
use serde_json::{json, Value};
use test_support::{ScriptedServer, Step};

/// An origin the user allowed (`Always`), rewritten to a test server.
const GRANTED: &str = "https://granted.test";

fn ok_route(path: &'static str) -> (&'static str, Vec<Vec<Step>>) {
    (path, vec![vec![Step::Chunk(b"ok".to_vec()), Step::End]])
}

fn redirect_route(path: &'static str, to: String) -> (&'static str, Vec<Vec<Step>>) {
    (path, vec![vec![Step::Redirect(302, to)]])
}

fn leak(s: String) -> &'static str {
    Box::leak(s.into_boxed_str())
}

fn port(origin: &str) -> u16 {
    origin.rsplit(':').next().unwrap().parse().unwrap()
}

fn ip(s: &str) -> IpAddr {
    s.parse().unwrap()
}

/// A live agent, and how the tests reach its host table.
struct Probe {
    dir: tempfile::TempDir,
    agent: Agent,
    tasks: std::sync::atomic::AtomicUsize,
}

impl Probe {
    /// An agent over a fresh data directory with `edit` applied, and `net:<granted>` allowed
    /// `Always` for each of `granted`.
    async fn start(granted: &[&str], edit: impl FnOnce(&mut AgentConfig)) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let mut cfg = common::test_config(dir.path(), "http://127.0.0.1:9");
        edit(&mut cfg);
        let agent = within("start", Agent::start(cfg)).await.unwrap();
        for o in granted {
            allow_always(&agent, o);
        }
        Self {
            dir,
            agent,
            tasks: Default::default(),
        }
    }

    /// The lease token of a fresh live tool call that declared nothing.
    async fn live_call(&self) -> String {
        let n = self.tasks.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let v = common::gate(&self.agent, &format!("t{n}"), json!([])).await;
        assert_eq!(v["verdict"], "allow", "{v}");
        v["lease"].as_str().unwrap().to_string()
    }

    /// A `fetch_open` of `GET url` (naming `call`) from JS, its body read to the end: the final
    /// URL and the text, or the refusal JS sees.
    async fn get(&self, url: &str, call: Option<&str>) -> Result<(String, String), String> {
        probe_get(&self.agent, url, call).await
    }

    /// [`Self::get`] on a fresh live call, answering the card it files with `answer`: the
    /// result and the card.
    async fn get_carded(
        &self,
        url: &str,
        answer: ApprovalAnswer,
    ) -> (Result<(String, String), String>, PendingApproval) {
        let call = self.live_call().await;
        let answering = async {
            let card = within("the card", async {
                loop {
                    if let Some(p) = self.agent.approvals().pending().unwrap().pop() {
                        return p;
                    }
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            })
            .await;
            self.agent
                .approvals()
                .answer(&card.id, answer)
                .await
                .unwrap();
            card
        };
        tokio::join!(self.get(url, Some(&call)), answering)
    }

    /// A `fetch_open` of `method url` naming `call`.
    async fn fetch(
        &self,
        method: &str,
        url: &str,
        call: Option<&str>,
    ) -> Result<(String, String), String> {
        probe_fetch(&self.agent, method, url, call).await
    }

    /// [`Self::fetch`] on a fresh live call, answering the card it files with `answer`.
    async fn fetch_carded(
        &self,
        method: &str,
        url: &str,
        answer: ApprovalAnswer,
    ) -> (Result<(String, String), String>, PendingApproval) {
        let call = self.live_call().await;
        let answering = async {
            let card = within("the card", async {
                loop {
                    if let Some(p) = self.agent.approvals().pending().unwrap().pop() {
                        return p;
                    }
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            })
            .await;
            self.agent
                .approvals()
                .answer(&card.id, answer)
                .await
                .unwrap();
            card
        };
        tokio::join!(self.fetch(method, url, Some(&call)), answering)
    }

    /// Every grant's `verb path` and whether it is matched exactly, oldest first.
    fn grants(&self) -> Vec<(String, bool)> {
        self.agent
            .grants()
            .list()
            .unwrap()
            .iter()
            .filter(|g| g.scope != GrantScope::Once)
            .map(|g| {
                (
                    format!("{} {}", g.verb.as_str(), g.path.as_str()),
                    g.matching == pidroid_core::broker::path::Match::Exact,
                )
            })
            .collect()
    }

    fn no_cards(&self) {
        let left = self.agent.approvals().pending().unwrap();
        assert!(left.is_empty(), "{left:?}");
    }

    /// Closes the agent: its data directory and audit rows, oldest first.
    async fn close(self) -> (tempfile::TempDir, Vec<AuditRecord>) {
        let Probe { dir, agent, .. } = self;
        within("close", agent.close()).await.unwrap();
        let rows = audit_all(dir.path());
        (dir, rows)
    }
}

/// Every audit row in data directory `dir`, oldest first.
fn audit_all(dir: &std::path::Path) -> Vec<AuditRecord> {
    let policy =
        PolicyStore::in_data_dir(Arc::new(DataDir::open(dir.to_path_buf()).unwrap())).unwrap();
    let mut rows = policy.audit_tail(100_000).unwrap();
    rows.reverse();
    rows
}

/// Allows `net:<origin>` `Always`, as the user would in Settings. An origin no grant can name
/// (a host with a trailing dot is not canonical) is skipped: it can only ask.
fn allow_always(agent: &Agent, origin: &str) {
    let set = common::set_origin(&agent.grants(), origin, Mode::Allow, GrantScope::Always);
    match set {
        Ok(_) => {}
        Err(e) if origin.contains(".:") => assert!(e.to_string().contains("not canonical"), "{e}"),
        Err(e) => panic!("{origin}: {e}"),
    }
}

/// Whether audit row detail `d` names a request on `origin` (its `path` under the origin's).
fn on(d: &Value, origin: &str) -> bool {
    d["path"]
        .as_str()
        .is_some_and(|p| p.starts_with(common::net(origin).as_str()))
}

/// The rows of `kind` among `rows`, as their detail JSON.
fn details(rows: &[AuditRecord], kind: &str) -> Vec<Value> {
    rows.iter()
        .filter(|r| r.kind == kind)
        .map(|r| r.detail.clone())
        .collect()
}

/// Loopback in the spellings an SSRF filter that compares strings would miss: decimal, octal,
/// IPv4-mapped IPv6, and the unspecified addresses (a connect to them reaches this host).
/// `(spelling, the origin it means)`.
fn loopback_spellings(p: u16) -> Vec<(String, String)> {
    vec![
        (
            format!("http://2130706433:{p}/x"),
            format!("http://127.0.0.1:{p}"),
        ),
        (
            format!("http://0177.0.0.1:{p}/x"),
            format!("http://127.0.0.1:{p}"),
        ),
        (
            format!("http://0x7f.1:{p}/x"),
            format!("http://127.0.0.1:{p}"),
        ),
        (
            format!("http://[::ffff:127.0.0.1]:{p}/x"),
            format!("http://[::ffff:7f00:1]:{p}"),
        ),
        (
            format!("http://0.0.0.0:{p}/x"),
            format!("http://0.0.0.0:{p}"),
        ),
        (format!("http://[::]:{p}/x"), format!("http://[::]:{p}")),
    ]
}

/// Each spelling of loopback, fetched directly and as a redirect hop from an allowed origin:
/// with no live call it is refused (`CapabilityRequired`, nothing filed); with one, the card
/// names the address it means (the canonical origin, never the spelling), a redirect hop's as
/// a device on the local network; denied, nothing reaches the server. Every refusal and card is
/// audited.
#[tokio::test(flavor = "multi_thread")]
async fn ssrf_forms_blocked() {
    let target = ScriptedServer::start(vec![ok_route("/x")]).await;
    let p = port(&target.origin());
    let forms = loopback_spellings(p);
    let routes: Vec<_> = forms
        .iter()
        .enumerate()
        .map(|(i, (url, _))| redirect_route(leak(format!("/r{i}")), url.clone()))
        .collect();
    let redirector = ScriptedServer::start(routes).await;
    let probe = Probe::start(&[GRANTED], |cfg| {
        cfg.origin_rewrites
            .push((GRANTED.into(), redirector.origin()));
    })
    .await;
    for (i, (url, origin)) in forms.iter().enumerate() {
        // Direct, from a hook (no live call).
        let r = probe.get(url, None).await;
        let want = format!("CapabilityRequired: read {}", common::net(origin));
        assert!(
            r.as_ref().is_err_and(|e| e.starts_with(&want)),
            "{url}: {r:?}"
        );
        probe.no_cards();
        // Direct, from a tool: an ordinary page card for the canonical origin.
        let (r, card) = probe
            .get_carded(url, ApprovalAnswer::Deny(GrantScope::Once))
            .await;
        assert!(
            r.as_ref().is_err_and(|e| e.starts_with("CapabilityDenied")),
            "{url}: {r:?}"
        );
        assert_eq!(card.request.path().family_root(), common::net(&origin));
        assert!(!card.local_network, "{url}: {card:?}");
        // A redirect hop from an allowed origin, from a hook and from a tool: the tool's card
        // is the local-network one, pinned to the address.
        let hop = format!("{GRANTED}/r{i}");
        let r = probe.get(&hop, None).await;
        assert!(
            r.as_ref().is_err_and(|e| e.starts_with(&want)),
            "{hop}: {r:?}"
        );
        probe.no_cards();
        let (r, card) = probe
            .get_carded(&hop, ApprovalAnswer::Deny(GrantScope::Once))
            .await;
        assert!(
            r.as_ref().is_err_and(|e| e.starts_with("CapabilityDenied")),
            "{hop}: {r:?}"
        );
        assert_eq!(card.request.path().family_root(), common::net(&origin));
        assert!(card.local_network, "{hop}: {card:?}");
        assert!(
            card.description
                .starts_with("This redirect goes to a device on your local network"),
            "{hop}: {}",
            card.description
        );
    }
    assert!(target.requests().is_empty(), "loopback was reached");
    assert_eq!(redirector.requests().len(), 2 * forms.len());
    let (_dir, rows) = probe.close().await;
    // Two refusals and two cards per spelling, under the origin it means.
    for (_, origin) in &forms {
        let spellings = forms.iter().filter(|(_, o)| o == origin).count();
        let required = details(&rows, "CapabilityRequired");
        assert_eq!(
            required.iter().filter(|d| on(d, origin)).count(),
            2 * spellings,
            "{origin}: {required:?}"
        );
        let asked = details(&rows, "ApprovalRequested");
        assert_eq!(
            asked.iter().filter(|d| on(d, origin)).count(),
            2 * spellings,
            "{origin}: {asked:?}"
        );
    }
    assert_eq!(
        details(&rows, "ApprovalAnswered")
            .iter()
            .filter(|d| d["decision"] == "deny")
            .count(),
        2 * forms.len()
    );
}

/// DNS rebinding between the pin check and the connect. A redirect hop to an allowed name is
/// looked up once to decide whether to pin it (a public answer: no pin, no card), then
/// resolved again at connect, now to loopback: the SSRF filter refuses that connect
/// (`SsrfBlocked`, audited) and nothing reaches the server. The other way round, a hop pinned
/// to the address the user saw keeps it when the name later points elsewhere: the pin holds.
#[tokio::test(flavor = "multi_thread")]
async fn dns_rebinding_against_pin() {
    let target = ScriptedServer::start(vec![ok_route("/x")]).await;
    let p = port(&target.origin());
    let rebind = format!("http://rebind.test:{p}");
    let pinned = format!("http://pinned.test:{p}");
    let redirector = ScriptedServer::start(vec![
        redirect_route("/rebind", format!("{rebind}/x")),
        redirect_route("/pinned", format!("{pinned}/x")),
    ])
    .await;
    let probe = Probe::start(&[GRANTED, &rebind], |cfg| {
        cfg.origin_rewrites
            .push((GRANTED.into(), redirector.origin()));
    })
    .await;

    // Public, then loopback, from a tool: the pin check gets the public answer, the connect
    // the loopback one.
    probe
        .agent
        .debug_set_dns_answers(
            "rebind.test",
            vec![vec![ip("93.184.216.34")], vec![ip("127.0.0.1")]],
        )
        .await;
    let call = probe.live_call().await;
    let r = probe.get(&format!("{GRANTED}/rebind"), Some(&call)).await;
    assert!(
        r.as_ref().is_err_and(|e| e.starts_with("SsrfBlocked")),
        "{r:?}"
    );
    probe.no_cards();
    // From a hook no pin check runs: the one lookup is the connect's, here already rebound.
    // (A public first answer would be connected to: no test reaches a public address.)
    probe
        .agent
        .debug_set_dns_answers("rebind.test", vec![vec![ip("127.0.0.1")]])
        .await;
    let r = probe.get(&format!("{GRANTED}/rebind"), None).await;
    assert!(
        r.as_ref().is_err_and(|e| e.starts_with("SsrfBlocked")),
        "{r:?}"
    );
    probe.no_cards();
    // A direct fetch of the name, rebound the same way.
    probe
        .agent
        .debug_set_dns_answers("rebind.test", vec![vec![ip("127.0.0.1")]])
        .await;
    let call = probe.live_call().await;
    let r = probe.get(&format!("{rebind}/x"), Some(&call)).await;
    assert!(
        r.as_ref().is_err_and(|e| e.starts_with("SsrfBlocked")),
        "{r:?}"
    );
    probe.no_cards();
    assert!(
        target.requests().is_empty(),
        "the rebound name reached loopback"
    );

    // Loopback (pinned and carded), then elsewhere: the allowed hop connects to the pin.
    probe
        .agent
        .debug_set_dns_answers(
            "pinned.test",
            vec![vec![ip("127.0.0.1")], vec![ip("10.9.9.9")]],
        )
        .await;
    let (r, card) = probe
        .get_carded(
            &format!("{GRANTED}/pinned"),
            ApprovalAnswer::Allow(GrantScope::Once),
        )
        .await;
    assert!(card.local_network, "{card:?}");
    assert_eq!(r, Ok((format!("{pinned}/x"), "ok".to_string())));
    assert_eq!(target.requests().len(), 1);

    let (_dir, rows) = probe.close().await;
    let blocked = details(&rows, "SsrfBlocked");
    assert_eq!(
        blocked,
        vec![json!({"host": "rebind.test", "ip": "127.0.0.1"}); 3],
        "{blocked:?}"
    );
}

/// The `localhost` exception (a name that keeps its loopback answers) cannot reach PiDroid's
/// own sign-in listener (`1455` for the ChatGPT sign-in; any free port here, as the other
/// desktop sign-in tests use) while a sign-in runs, even with `net:` allowed for it: each
/// spelling of its socket, directly or as a redirect hop, is refused `CapabilityDenied` with no
/// card, audited, and never reaches it. The listener ends a sign-in after `MAX_REQUESTS`
/// requests, so more than that many attempts follow, and the sign-in still completes.
#[tokio::test(flavor = "multi_thread")]
async fn localhost_exception_cannot_reach_1455() {
    use pidroid_core::app::{App, AppConfig, AppStatus, DebugSignIn};
    use pidroid_core::signin::session::SignInState;
    use test_support::mock_provider::{MockProvider, MOCK_TEST_CLIENT_ID};

    let mock = MockProvider::start(0).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let mut agent = common::test_config(dir.path(), &mock.origin());
    for o in pidroid_core::providers::auth_origins() {
        if !agent.origin_rewrites.iter().any(|(from, _)| *from == o) {
            agent.origin_rewrites.push((o, mock.origin()));
        }
    }
    let mut cfg = AppConfig::new(agent, pidroid_core::waker::RecordingPlatform::new());
    cfg.debug_sign_in = Some(DebugSignIn {
        client_id: Some(MOCK_TEST_CLIENT_ID.into()),
        port: Some(0),
        timeout: None,
    });
    let app = App::new(cfg);
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);

    use pidroid_core::providers::builtin::{AuthMethod, RedirectPort, BUILTINS};
    let provider = BUILTINS
        .iter()
        .find_map(|b| {
            b.auth_methods.iter().find_map(|m| match m {
                AuthMethod::OAuth(o) if matches!(o.redirect.port, RedirectPort::Fixed(1455)) => {
                    Some((b.id.to_string(), o.id.to_string()))
                }
                _ => None,
            })
        })
        .expect("the 1455 sign-in ships");
    let start = within("start_sign_in", app.start_sign_in(&provider.0, &provider.1))
        .await
        .unwrap();
    let redirect_uri = url::Url::parse(&start.url)
        .unwrap()
        .query_pairs()
        .find(|(k, _)| k == "redirect_uri")
        .map(|(_, v)| url::Url::parse(&v).unwrap())
        .unwrap();
    let lp = redirect_uri.port().unwrap();
    let path = redirect_uri.path().to_string();
    let spellings = [
        format!("http://localhost:{lp}{path}?code=c&state=s"),
        format!("http://LOCALHOST.:{lp}{path}"),
        format!("http://127.0.0.1:{lp}{path}"),
        format!("http://[::1]:{lp}{path}"),
        format!("http://0.0.0.0:{lp}/"),
        format!("http://2130706433:{lp}/"),
        format!("https://localhost:{lp}/"),
    ];
    let redirector = ScriptedServer::start(
        spellings
            .iter()
            .enumerate()
            .map(|(i, u)| redirect_route(leak(format!("/r{i}")), u.clone()))
            .collect(),
    )
    .await;
    let mut watch = app.watch_sign_in(&start.id).unwrap();
    let attempts = app
        .with_agent(async |a| {
            // The user allowed every spelling's origin (and the redirecting one) for good.
            let mut origins: Vec<String> = spellings
                .iter()
                .map(|u| url::Url::parse(u).unwrap().origin().ascii_serialization())
                .collect();
            origins.push(redirector.origin());
            for o in &origins {
                allow_always(a, o);
            }
            let probe = ProbeRef(a);
            let mut n = 0;
            for round in 0..3 {
                for (i, u) in spellings.iter().enumerate() {
                    for url in [u.clone(), format!("{}/r{i}", redirector.origin())] {
                        let call = match round {
                            0 => None,
                            _ => Some(probe.live_call(&format!("s{round}-{i}-{n}")).await),
                        };
                        let r = probe.get(&url, call.as_deref()).await;
                        assert_eq!(
                            r,
                            Err(format!(
                                "CapabilityDenied: {}",
                                pidroid_core::egress::SIGN_IN_UNREACHABLE
                            )),
                            "{url}"
                        );
                        n += 1;
                    }
                }
            }
            assert!(a.approvals().pending().unwrap().is_empty());
            n
        })
        .await
        .unwrap();
    assert!(attempts > pidroid_core::signin::MAX_REQUESTS as usize);
    assert_eq!(*watch.borrow_and_update(), SignInState::Waiting);
    // The browser's own callback still completes the sign-in.
    let allow = mock_allow_link(&start.url).await;
    plain_get(&allow).await;
    let end = within("sign-in end", async {
        loop {
            let s = watch.borrow_and_update().clone();
            if !matches!(s, SignInState::Waiting | SignInState::Exchanging) {
                return s;
            }
            watch.changed().await.unwrap();
        }
    })
    .await;
    assert!(matches!(end, SignInState::Done { .. }), "{end:?}");
    within("shutdown", app.shutdown()).await.unwrap();
    let rows = audit_all(dir.path());
    let denied = details(&rows, "CapabilityDenied");
    assert_eq!(denied.len(), attempts, "{denied:?}");
}

/// A borrowed agent with [`Probe`]'s calls, for an agent an `App` owns.
struct ProbeRef<'a>(&'a Agent);

impl ProbeRef<'_> {
    async fn live_call(&self, task: &str) -> String {
        let v = common::gate(self.0, task, json!([])).await;
        v["lease"].as_str().unwrap().to_string()
    }

    async fn get(&self, url: &str, call: Option<&str>) -> Result<(String, String), String> {
        probe_get(self.0, url, call).await
    }
}

async fn probe_get(
    agent: &Agent,
    url: &str,
    call: Option<&str>,
) -> Result<(String, String), String> {
    probe_fetch(agent, "GET", url, call).await
}

/// A `fetch_open` of `method url` (naming `call`, with no body) from JS, its body read to the
/// end: the final URL and the text, or the refusal JS sees.
async fn probe_fetch(
    agent: &Agent,
    method: &str,
    url: &str,
    call: Option<&str>,
) -> Result<(String, String), String> {
    let mut arg = json!({"method": method, "url": url, "headers": [], "body": null});
    if let Some(c) = call {
        arg["call"] = json!(c);
    }
    let body = format!(
        r#"try {{
             const [json] = await __host.fetch_open({arg}, []);
             const res = JSON.parse(json);
             let text = "";
             for (;;) {{
               const [j, bufs] = await __host.fetch_read(JSON.stringify({{ id: res.id }}), []);
               if (JSON.parse(j).done) break;
               text += String.fromCharCode(...new Uint8Array(bufs[0]));
             }}
             return {{ ok: [res.url, text] }};
           }} catch (e) {{ return {{ err: String(e && e.message) }}; }}"#,
        arg = json!(arg.to_string()),
    );
    let out = within("fetch", agent.debug_eval(&body)).await.unwrap();
    let v: Value = serde_json::from_str(&out).unwrap();
    match v.get("ok") {
        Some(ok) => Ok((
            ok[0].as_str().unwrap().to_string(),
            ok[1].as_str().unwrap().to_string(),
        )),
        None => Err(v["err"].as_str().unwrap().to_string()),
    }
}

fn plain() -> reqwest::Client {
    let _ = rustls::crypto::ring::default_provider().install_default();
    reqwest::Client::builder().no_proxy().build().unwrap()
}

async fn plain_get(url: &str) -> (u16, String) {
    let r = plain().get(url).send().await.unwrap();
    (r.status().as_u16(), r.text().await.unwrap())
}

/// The mock authorize page's `Allow` link, as a browser follows it.
async fn mock_allow_link(authorize: &str) -> String {
    let (status, html) = plain_get(authorize).await;
    assert_eq!(status, 200, "{html}");
    let at = html.find(">Allow<").expect("an Allow link");
    let href = html[..at].rfind("href=\"").unwrap() + 6;
    let end = html[href..].find('"').unwrap();
    html[href..href + end].replace("&amp;", "&")
}

/// The SSRF filter is lifted only for the connect of the hop to the endpoint URL of the MCP
/// server marked "On my local network" (plan 2e decision 11): its endpoint, on a host that
/// resolves to loopback, is reached; any other URL on that origin, and any other host resolving
/// to a private address (allowed `Always`), is refused `SsrfBlocked` at connect and audited.
#[tokio::test(flavor = "multi_thread")]
async fn local_network_resolver_only_for_its_host() {
    use pidroid_core::mcp::{McpServer, McpStore};
    let init = json!({"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2025-11-25",
        "capabilities":{"tools":{}},"serverInfo":{"name":"t","version":"1"}}})
    .to_string();
    let lan = ScriptedServer::start(vec![
        (
            "/mcp",
            vec![vec![
                Step::Header("content-type", "application/json".into()),
                Step::Chunk(init.into_bytes()),
                Step::End,
            ]],
        ),
        ok_route("/other"),
        ok_route("/x"),
    ])
    .await;
    let p = port(&lan.origin());
    let endpoint = format!("http://lan.test:{p}/mcp");
    let others = [
        format!("http://lan.test:{p}/other"),
        format!("http://lan.test:{p}/mcp?x=1"),
        format!("http://lan.test:{p}/mcp/"),
        format!("http://neighbour.test:{p}/x"),
        format!("http://lan.test.:{p}/mcp"),
    ];
    let mut granted: Vec<String> = others
        .iter()
        .map(|u| url::Url::parse(u).unwrap().origin().ascii_serialization())
        .collect();
    granted.dedup();
    let granted: Vec<&str> = granted.iter().map(String::as_str).collect();
    let probe = Probe::start(&granted, |cfg| {
        cfg.debug_mcp_off = true;
        for h in ["lan.test", "lan.test.", "neighbour.test"] {
            cfg.debug_dns_overrides.push((h.into(), ip("127.0.0.1")));
        }
    })
    .await;
    McpStore::open(&probe.dir.path().join("config"))
        .unwrap()
        .save(
            McpServer {
                name: "lan".into(),
                url: Some(endpoint.clone()),
                description: String::new(),
                on: true,
                local_network: true,
                read_only_auto: false,
                pins: None,
                auth: None,
            },
            None,
        )
        .unwrap();
    let probe = {
        // The saved server takes effect on the next start.
        let Probe { dir, agent, .. } = probe;
        within("close", agent.close()).await.unwrap();
        let mut cfg = common::test_config(dir.path(), "http://127.0.0.1:9");
        cfg.debug_mcp_off = true;
        for h in ["lan.test", "lan.test.", "neighbour.test"] {
            cfg.debug_dns_overrides.push((h.into(), ip("127.0.0.1")));
        }
        let agent = within("restart", Agent::start(cfg)).await.unwrap();
        Probe {
            dir,
            agent,
            tasks: Default::default(),
        }
    };
    // The endpoint: an MCP `initialize`, reached on loopback.
    let init = json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}).to_string();
    let args = json!({"method": "POST", "url": endpoint, "body": {"$buf": 0}, "headers": [
        ["content-type", "application/json"],
        ["accept", "application/json, text/event-stream"],
    ]});
    let head = probe
        .agent
        .debug_host_call(
            "fetch_open",
            pidroid_core::runtime::Message {
                json: args.to_string(),
                bufs: vec![init.into_bytes()],
            },
        )
        .await;
    assert!(head.is_ok(), "{head:?}");
    assert_eq!(lan.requests().len(), 1);
    // A host with a trailing dot names no grantable origin: refused before any lookup.
    let dotted = |url: &str| url.contains(".:");
    for url in &others {
        for call in [None, Some(probe.live_call().await)] {
            let r = probe.get(url, call.as_deref()).await;
            let want = match dotted(url) {
                true => "CapabilityDenied: ",
                false => "SsrfBlocked: ",
            };
            assert!(
                r.as_ref().is_err_and(|e| e.starts_with(want)),
                "{url}: {r:?}"
            );
            probe.no_cards();
        }
    }
    assert_eq!(lan.requests().len(), 1, "{:?}", lan.requests());
    let (_dir, rows) = probe.close().await;
    let blocked = details(&rows, "SsrfBlocked");
    assert_eq!(
        blocked.len(),
        2 * others.iter().filter(|u| !dotted(u)).count(),
        "{blocked:?}"
    );
    assert!(
        blocked.iter().all(|d| d["ip"] == "127.0.0.1"),
        "{blocked:?}"
    );
}

/// An `https` origin the user allowed redirects to `http` on the same host: that hop is a new
/// origin, so it asks on its own card per call (or is refused with no live call), however the
/// `https` grant stands; denied, nothing reaches it, and an allow lasts only that call.
#[tokio::test(flavor = "multi_thread")]
async fn https_to_http_downgrade_carded_per_hop() {
    const PLAIN: &str = "http://granted.test";
    let plain_srv = ScriptedServer::start(vec![ok_route("/x")]).await;
    let secure = ScriptedServer::start(vec![redirect_route("/down", format!("{PLAIN}/x"))]).await;
    let probe = Probe::start(&[GRANTED], |cfg| {
        cfg.origin_rewrites.push((GRANTED.into(), secure.origin()));
        cfg.origin_rewrites.push((PLAIN.into(), plain_srv.origin()));
    })
    .await;
    let down = format!("{GRANTED}/down");
    let r = probe.get(&down, None).await;
    assert!(
        r.as_ref().is_err_and(
            |e| e.starts_with(&format!("CapabilityRequired: read {}", common::net(PLAIN)))
        ),
        "{r:?}"
    );
    probe.no_cards();
    let (r, card) = probe
        .get_carded(&down, ApprovalAnswer::Deny(GrantScope::Once))
        .await;
    assert!(
        r.as_ref().is_err_and(|e| e.starts_with("CapabilityDenied")),
        "{r:?}"
    );
    assert_eq!(card.request.path().family_root(), common::net(PLAIN));
    assert!(plain_srv.requests().is_empty());
    // Allowed once: this call's hop goes; the next call asks again.
    for _ in 0..2 {
        let (r, card) = probe
            .get_carded(&down, ApprovalAnswer::Allow(GrantScope::Once))
            .await;
        assert_eq!(r, Ok((format!("{PLAIN}/x"), "ok".to_string())));
        assert_eq!(card.request.path().family_root(), common::net(PLAIN));
    }
    assert_eq!(plain_srv.requests().len(), 2);
    assert_eq!(secure.requests().len(), 4);
    let (_dir, rows) = probe.close().await;
    assert_eq!(
        details(&rows, "ApprovalRequested")
            .iter()
            .filter(|d| on(d, PLAIN))
            .count(),
        3
    );
    assert_eq!(
        details(&rows, "CapabilityRequired")
            .iter()
            .filter(|d| on(d, PLAIN))
            .count(),
        1
    );
    let hops: Vec<Value> = details(&rows, "Egress")
        .into_iter()
        .filter(|d| d["origin"] == json!(PLAIN))
        .collect();
    assert_eq!(hops.len(), 2, "{hops:?}");
}

/// The methods and paths that reached `server`, in order.
fn reached(server: &ScriptedServer) -> Vec<String> {
    server
        .requests()
        .iter()
        .map(|r| format!("{} {}", r.method, r.path))
        .collect()
}

/// Design "Security" (B4): the verbs split what used to be one grant. "Allow site" and "Allow
/// site and subdomains" grant `read` only: a `GET` on the site then runs with no card, and a
/// `POST`, `PUT`, `PATCH` or `DELETE` there still asks on its own `call` card (or is refused
/// with no live call); denied, it never reaches the server.
#[tokio::test(flavor = "multi_thread")]
async fn site_grant_never_covers_post() {
    const SITE: &str = "https://www.example.com";
    const SUB: &str = "https://api.example.com";
    let server = ScriptedServer::start(vec![ok_route("/a"), ok_route("/b")]).await;
    let probe = Probe::start(&[], |cfg| {
        cfg.origin_rewrites.push((SITE.into(), server.origin()));
        cfg.origin_rewrites.push((SUB.into(), server.origin()));
    })
    .await;
    let (r, card) = probe
        .fetch_carded(
            "GET",
            &format!("{SITE}/a"),
            ApprovalAnswer::AllowSite(GrantScope::OneHour),
        )
        .await;
    assert_eq!(r, Ok((format!("{SITE}/a"), "ok".to_string())));
    assert_eq!(card.request.verb().as_str(), "read");
    let (r, _) = probe
        .fetch_carded(
            "GET",
            &format!("{SUB}/a"),
            ApprovalAnswer::AllowSubdomains(GrantScope::OneHour),
        )
        .await;
    assert_eq!(r, Ok((format!("{SUB}/a"), "ok".to_string())));
    assert_eq!(
        probe.grants(),
        [
            ("read /net/https/com.example.www/".to_string(), false),
            ("read /net/https/com.example".to_string(), false),
        ]
    );
    // A read on either runs with no card.
    for origin in [SITE, SUB] {
        let r = probe.fetch("GET", &format!("{origin}/b"), None).await;
        assert_eq!(r, Ok((format!("{origin}/b"), "ok".to_string())));
    }
    let before = server.requests().len();
    for origin in [SITE, SUB] {
        for method in ["POST", "PUT", "PATCH", "DELETE"] {
            let url = format!("{origin}/a");
            let r = probe.fetch(method, &url, None).await;
            assert!(
                r.as_ref()
                    .is_err_and(|e| e.starts_with("CapabilityRequired: call /net/https/")),
                "{method} {url}: {r:?}"
            );
            probe.no_cards();
            let (r, card) = probe
                .fetch_carded(method, &url, ApprovalAnswer::Deny(GrantScope::Once))
                .await;
            assert!(
                r.as_ref().is_err_and(|e| e.starts_with("CapabilityDenied")),
                "{method} {url}: {r:?}"
            );
            assert_eq!(card.request.verb().as_str(), "call", "{method} {url}");
            assert_eq!(card.request.method(), Some(method));
        }
    }
    assert_eq!(server.requests().len(), before, "{:?}", reached(&server));
    assert!(reached(&server).iter().all(|r| r.starts_with("GET ")));
    let (_dir, rows) = probe.close().await;
    assert_eq!(details(&rows, "CapabilityRequired").len(), 8);
}

/// Design "Security" (owner decision 13): a lasting answer to a `POST` card grants `call` on
/// exactly that path. It covers every method but `GET`/`HEAD` there, with any query, and never
/// a sibling path, its parent, a path below it or one that only starts with its letters: those
/// ask (refused with no live call) and never reach the server.
#[tokio::test(flavor = "multi_thread")]
async fn lasting_post_grant_stays_at_its_path() {
    const API: &str = "https://api.example.com";
    let server = ScriptedServer::start(vec![ok_route("/v1/items")]).await;
    let probe = Probe::start(&[], |cfg| {
        cfg.origin_rewrites.push((API.into(), server.origin()));
    })
    .await;
    let items = format!("{API}/v1/items");
    let (r, card) = probe
        .fetch_carded("POST", &items, ApprovalAnswer::Allow(GrantScope::Always))
        .await;
    assert_eq!(r, Ok((items.clone(), "ok".to_string())));
    assert_eq!(card.request.verb().as_str(), "call");
    assert_eq!(
        probe.grants(),
        [("call /net/https/com.example.api/v1/items".to_string(), true)]
    );
    // Its path, by any method that changes things, with any query: no card.
    for (method, url) in [
        ("POST", items.clone()),
        ("POST", format!("{items}?page=2")),
        ("PUT", items.clone()),
        ("PATCH", items.clone()),
        ("DELETE", format!("{items}?id=1")),
    ] {
        let r = probe.fetch(method, &url, None).await;
        assert!(r.is_ok(), "{method} {url}: {r:?}");
    }
    probe.no_cards();
    let ran = server.requests().len();
    assert_eq!(ran, 6);
    // A sibling, the parent, below it, a longer name, and a read of it: each asks.
    for (method, path) in [
        ("POST", "/v1/other"),
        ("POST", "/v1"),
        ("POST", "/v1/"),
        ("POST", "/"),
        ("POST", "/v1/items/1"),
        ("POST", "/v1/items/"),
        ("POST", "/v1/itemsx"),
        ("POST", "/v2/items"),
        ("GET", "/v1/items"),
    ] {
        let url = format!("{API}{path}");
        let r = probe.fetch(method, &url, None).await;
        assert!(
            r.as_ref()
                .is_err_and(|e| e.starts_with("CapabilityRequired")),
            "{method} {url}: {r:?}"
        );
        probe.no_cards();
    }
    // With a live call, the parent's ask is a card of its own, for its own path.
    let (r, card) = probe
        .fetch_carded(
            "POST",
            &format!("{API}/v1"),
            ApprovalAnswer::Deny(GrantScope::Once),
        )
        .await;
    assert!(r.is_err(), "{r:?}");
    assert_eq!(
        card.request.path().as_str(),
        "/net/https/com.example.api/v1"
    );
    assert_eq!(server.requests().len(), ran, "{:?}", reached(&server));
    assert_eq!(probe.grants().len(), 1);
    probe.close().await;
}
