//! One sign-in (spec "Sign-in session", C12–C14, C20; plan Task 6): its PKCE pair, `state`,
//! `nonce`, loopback listener, authorize URL, exchange, store and end.
//!
//! **One owner per outcome.** The claim in [`Expect::claimed`] is shared by the listener, the
//! paste path ([`SignInSession::finish`]), the timeout, [`SignInSession::cancel`] and app
//! shutdown. Whoever takes it decides how the sign-in ends, and nobody else does:
//! - a callback the listener or the paste path claims is exchanged (at most once: F5) on a task
//!   of its own, so neither a cancel nor a closed connection abandons an exchange already sent
//!   (spec step 5); its result is stored, unless a cancel came during it, and ends the sign-in;
//! - a cancel, the timeout or shutdown that takes the claim ends the sign-in at once;
//! - a cancel (a new start, shutdown, no browser) that finds the claim taken closes the listener
//!   and records itself in the session's `cancelled`. The exchange still finishes, but its
//!   result is not stored and the sign-in ends as that cancel says, so the old credential stays
//!   (spec step 5 as amended, rulings I1). The cancel is read once more right before the
//!   credential is written, with no `.await` between (rulings 11), so one that comes during the
//!   `boot_lock` wait still wins. The only window left is the synchronous write after that
//!   read: a cancel then is too late, and the sign-in ends `Done`. The timeout leaves the
//!   outcome to the owner.
//!
//! **Ending** closes the listener and every connection it accepted (C12). A callback the browser
//! delivered gets its page first: the listener ends itself once that answer is written, and the
//! session then waits for it. Every other end closes it before the final state is published, so
//! a watcher that sees the end finds the port free.
//!
//! The verifier, `state` and `nonce` are [`Zeroizing`] and dropped with the session. Nothing
//! here logs the authorize URL, a code or a token.

use std::collections::BTreeMap;
use std::fmt;
use std::future::Future;
use std::net::Ipv4Addr;
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::Duration;

use futures::FutureExt as _;
use tokio::sync::watch;
use zeroize::Zeroizing;

use super::exchange::{exchange_key, exchange_tokens, ExchangeError};
use super::listener::{check_callback, Callback, Complete, Expect, Listener, Outcome, Reject};
use super::pkce::{ct_eq, pkce, random_token, uuid_v4};
use super::READ_TIMEOUT;
use crate::app::App;
use crate::mcp::oauth::discovery::SignInFail;
use crate::providers::builtin::{BuiltinProvider, OAuthMethod, OAuthResult};
use crate::secrets::{Credential, OAuthCredential};

/// The paste fallback's refusal (Copy).
pub const NOT_THIS_SIGN_IN: &str = "Sign-in failed: the pasted address is not this sign-in's";
/// The prefix of every failure (Copy).
const FAILED: &str = "Sign-in failed: ";
/// Why a sign-in failed when its credential could not be stored (plan Task 6 decision: the Copy
/// list has no reason for it).
const NOT_STORED: &str = "the sign-in could not be stored";

/// Where a sign-in stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SignInState {
    /// Waiting for the browser (or a pasted address).
    Waiting,
    /// A callback was claimed; its code is being exchanged and stored.
    Exchanging,
    /// Stored; `provider` is the row's display name.
    Done {
        provider: String,
    },
    /// `reason` is the full Copy text, `Sign-in failed: <reason>`.
    Failed {
        reason: String,
    },
    Cancelled,
    TimedOut,
}

impl SignInState {
    /// Whether the sign-in has ended.
    pub fn is_terminal(&self) -> bool {
        !matches!(self, Self::Waiting | Self::Exchanging)
    }
}

/// What a started sign-in gives the UI: Kotlin opens `url`.
#[derive(Clone)]
pub struct SignInStart {
    pub id: String,
    /// The authorize URL: it holds `state` and the PKCE challenge, never the verifier.
    pub url: String,
    pub provider_name: String,
    pub method_label: String,
    /// When the sign-in times out, in ms since the Unix epoch.
    pub expires_at_ms: i64,
}

impl fmt::Debug for SignInStart {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SignInStart")
            .field("id", &self.id)
            .field("url", &"<redacted>")
            .field("provider_name", &self.provider_name)
            .field("method_label", &self.method_label)
            .field("expires_at_ms", &self.expires_at_ms)
            .finish()
    }
}

/// How a sign-in ended without an exchange.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stop {
    /// The user cancelled, a new sign-in started, or the app shut down.
    Cancelled,
    /// Kotlin found no browser to open the URL in (Decision 7).
    NoBrowser,
    TimedOut,
}

/// What [`SignInSession::start`] needs.
#[derive(Clone)]
pub(crate) struct Params {
    pub provider: &'static BuiltinProvider,
    pub method: &'static OAuthMethod,
    /// The port to bind (`0`: any).
    pub port: u16,
    /// The `client_id` the authorize URL sends (methods with one).
    pub client_id: String,
    /// The install id (`ext_agent_host_id`), for methods with a `client_id`.
    pub install_id: Option<String>,
    pub timeout: Duration,
    /// Test-only origin rewrites applied to the authorize URL (loopback targets only).
    pub rewrites: Vec<(String, String)>,
    pub now_ms: i64,
    pub app: Weak<App>,
}

/// A running sign-in.
pub struct SignInSession {
    id: String,
    provider: &'static BuiltinProvider,
    method: &'static OAuthMethod,
    verifier: Zeroizing<String>,
    /// The expected `state` (methods that send one), also in [`Self::expect`].
    state: Option<Zeroizing<String>>,
    nonce: Option<Zeroizing<String>>,
    /// The paste path's copy of the listener's [`Expect`]; both share one claim.
    expect: Expect,
    port: u16,
    redirect_uri: String,
    /// `None` once ending began.
    listener: Mutex<Option<Listener>>,
    /// A cancel that found the claim taken (rulings, I1): the claimed exchange's result is not
    /// stored, and the sign-in ends as this says. Set at most once.
    cancelled: OnceLock<Stop>,
    tx: watch::Sender<SignInState>,
    app: Weak<App>,
    /// The core runtime: every task of the session runs there.
    rt: tokio::runtime::Handle,
}

impl fmt::Debug for SignInSession {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SignInSession")
            .field("id", &self.id)
            .field("provider", &self.provider.id)
            .field("method", &self.method.id)
            .field("verifier", &"<redacted>")
            .field("state", &self.state.as_ref().map(|_| "<redacted>"))
            .field("nonce", &self.nonce.as_ref().map(|_| "<redacted>"))
            .field("expect", &self.expect)
            .field("port", &self.port)
            .field("redirect_uri", &"<redacted>")
            .field("state_now", &*self.tx.borrow())
            .finish_non_exhaustive()
    }
}

impl SignInSession {
    /// Generates the sign-in's secrets, binds its listener and builds its authorize URL. A bind
    /// failure is returned as is. Call on the core runtime.
    pub(crate) async fn start(p: Params) -> std::io::Result<(Arc<Self>, SignInStart)> {
        let m = p.method;
        let pair = pkce();
        let siwc = m.client_id.is_some();
        let state = siwc.then(random_token);
        let nonce = siwc.then(random_token);
        let suffix = m.redirect.random_suffix.then(uuid_v4);
        let path = format!("{}{}", m.redirect.path, suffix.as_deref().unwrap_or(""));
        let claimed = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let expect = || Expect {
            path: path.clone(),
            state: state.clone(),
            need_client_id: siwc,
            iss: None,
            claimed: claimed.clone(),
        };
        let (for_listener, for_paste) = (expect(), expect());
        // The completion reaches the session once it exists; it holds no strong reference, so
        // the listener (inside the session) and the session form no cycle.
        let me: Arc<OnceLock<Weak<SignInSession>>> = Arc::new(OnceLock::new());
        let complete: Complete = {
            let me = me.clone();
            Arc::new(move |outcome: Outcome| {
                let session = me.get().and_then(Weak::upgrade);
                async move {
                    match session {
                        Some(s) => s.run(outcome, true).await,
                        None => false,
                    }
                }
                .boxed()
            })
        };
        let listener =
            Listener::bind(p.port, for_listener, p.provider.name.to_owned(), complete).await?;
        let port = listener.port();
        let redirect_uri = m.redirect_uri(port, suffix.as_deref());
        let url = authorize_url(&p, &pair.challenge, &redirect_uri, &state, &nonce);
        let (tx, _) = watch::channel(SignInState::Waiting);
        let session = Arc::new(Self {
            id: uuid_v4(),
            provider: p.provider,
            method: m,
            verifier: pair.verifier,
            state,
            nonce,
            expect: for_paste,
            port,
            redirect_uri,
            listener: Mutex::new(Some(listener)),
            cancelled: OnceLock::new(),
            tx,
            app: p.app,
            rt: tokio::runtime::Handle::current(),
        });
        let _ = me.set(Arc::downgrade(&session));
        let ms = i64::try_from(p.timeout.as_millis()).unwrap_or(i64::MAX);
        let start = SignInStart {
            id: session.id.clone(),
            url,
            provider_name: p.provider.name.to_owned(),
            method_label: m.label.to_owned(),
            expires_at_ms: p.now_ms.saturating_add(ms),
        };
        Ok((session, start))
    }

    /// Test-only: a session with the given secrets and no listener or app, for `Debug` checks.
    #[cfg(feature = "test-hooks")]
    pub fn debug_for_test(verifier: &str, state: &str, nonce: &str, path: &str) -> Arc<Self> {
        let b = crate::providers::builtin("openai").expect("the OpenAI row");
        let m = b.oauth_methods().next().expect("an OAuth method");
        Arc::new(Self {
            id: "test".into(),
            provider: b,
            method: m,
            verifier: Zeroizing::new(verifier.into()),
            state: Some(Zeroizing::new(state.into())),
            nonce: Some(Zeroizing::new(nonce.into())),
            expect: Expect {
                path: path.into(),
                state: Some(Zeroizing::new(state.into())),
                need_client_id: true,
                iss: None,
                claimed: Arc::default(),
            },
            port: 1,
            redirect_uri: format!("http://127.0.0.1:1{path}"),
            listener: Mutex::new(None),
            cancelled: OnceLock::new(),
            tx: watch::channel(SignInState::Waiting).0,
            app: Weak::new(),
            rt: tokio::runtime::Builder::new_current_thread()
                .build()
                .expect("a runtime")
                .handle()
                .clone(),
        })
    }

    pub(crate) fn id(&self) -> &str {
        &self.id
    }

    /// The sign-in's state, now and on every change.
    pub fn watch(&self) -> watch::Receiver<SignInState> {
        self.tx.subscribe()
    }

    /// Ends the sign-in after `timeout` unless it ended first. A timeout that finds the claim
    /// taken does nothing: the exchange decides.
    pub(crate) fn arm_timeout(self: &Arc<Self>, timeout: Duration) {
        let me = Arc::downgrade(self);
        let mut rx = self.watch();
        self.rt.spawn(async move {
            tokio::select! {
                _ = tokio::time::sleep(timeout) => {
                    let ending = me.upgrade().map(|s| s.end(Stop::TimedOut));
                    if let Some(ending) = ending {
                        ending.await;
                    }
                }
                _ = async { let _ = rx.wait_for(SignInState::is_terminal).await; } => {}
            }
        });
    }

    /// Cancels the sign-in (`no_browser`: Kotlin found no browser, which fails it). The claim is
    /// taken before this returns, so no callback is exchanged after it; the listener closes on
    /// the core runtime. An exchange already sent still finishes, but its result is not stored
    /// (rulings, I1).
    pub fn cancel(self: &Arc<Self>, no_browser: bool) {
        let stop = if no_browser {
            Stop::NoBrowser
        } else {
            Stop::Cancelled
        };
        self.rt.spawn(self.end(stop));
    }

    /// Ends the sign-in for `stop`. The claim is taken now, before the returned future runs; a
    /// cancel that finds it taken is recorded now too.
    pub(crate) fn end(self: &Arc<Self>, stop: Stop) -> impl Future<Output = ()> + Send + 'static {
        let owner = self.expect.try_claim();
        if !owner && stop != Stop::TimedOut {
            let _ = self.cancelled.set(stop);
        }
        let me = self.clone();
        async move {
            if !owner {
                // The claim's owner ends the sign-in. A cancel still closes the listener (a
                // browser waiting for its page gets none) and has the owner skip the store;
                // the timeout leaves it to the owner.
                if stop != Stop::TimedOut {
                    me.close_listener().await;
                }
                return;
            }
            let (state, outcome) = stopped(stop);
            me.close_listener().await;
            me.ended(state, &outcome).await;
        }
    }

    /// The paste fallback (C13): `callback_url` as the browser showed it. It must be this
    /// sign-in's redirect (`http`, `127.0.0.1`, the listener's port, the exact path) and pass
    /// the listener's own checks ([`check_callback`], F5); otherwise it is refused with
    /// [`NOT_THIS_SIGN_IN`] and the sign-in keeps waiting. A callback the browser claimed first
    /// is left to it (`Ok`). Otherwise the code is exchanged and stored here, on a task of its
    /// own, and this returns once the sign-in has ended; the state tells how.
    pub async fn finish(self: &Arc<Self>, callback_url: &str) -> Result<(), String> {
        let Some(query) = self.pasted_query(callback_url) else {
            return Err(NOT_THIS_SIGN_IN.into());
        };
        let outcome = match check_callback(&self.expect, &query).map_err(Reject::ending) {
            Ok(callback) => Outcome::Claimed(callback),
            Err(Some(outcome)) => outcome,
            Err(None) => return Err(NOT_THIS_SIGN_IN.into()),
        };
        drop(query);
        if !self.expect.try_claim() {
            return Ok(());
        }
        let me = self.clone();
        let _ = self
            .rt
            .spawn(async move { me.run(outcome, false).await })
            .await;
        Ok(())
    }

    /// The query of a pasted redirect, when it is this sign-in's.
    fn pasted_query(&self, input: &str) -> Option<Zeroizing<String>> {
        let trimmed = input.trim();
        let without_fragment = trimmed.split('#').next().unwrap_or("");
        let url = url::Url::parse(without_fragment).ok()?;
        let ours = url.scheme() == "http"
            && url.username().is_empty()
            && url.password().is_none()
            && url.host() == Some(url::Host::Ipv4(Ipv4Addr::LOCALHOST))
            && url.port() == Some(self.port)
            && ct_eq(url.path().as_bytes(), self.expect.path.as_bytes());
        ours.then(|| Zeroizing::new(url.query().unwrap_or("").to_owned()))
    }

    /// The session's one completion (F5), run by the claim's owner: the listener
    /// (`from_browser`, which answers the browser with the result) or the paste path.
    async fn run(self: Arc<Self>, outcome: Outcome, from_browser: bool) -> bool {
        let name = self.provider.name;
        let (state, audit, ok) = match outcome {
            Outcome::Claimed(callback) => {
                self.tx.send_replace(SignInState::Exchanging);
                let exchanged = self.exchange(callback).await;
                // A cancel during the exchange wins (rulings, I1): nothing is stored.
                if let Some(&stop) = self.cancelled.get() {
                    drop(exchanged);
                    let (s, a) = stopped(stop);
                    (s, a, false)
                } else {
                    match self.store(exchanged).await {
                        Ok(true) => (
                            SignInState::Done {
                                provider: name.to_owned(),
                            },
                            "ok".to_owned(),
                            true,
                        ),
                        // A cancel came before the write: nothing was stored.
                        Ok(false) => {
                            let (s, a) =
                                stopped(self.cancelled.get().copied().unwrap_or(Stop::Cancelled));
                            (s, a, false)
                        }
                        Err(reason) => {
                            let (s, a) = failure(&reason);
                            (s, a, false)
                        }
                    }
                }
            }
            Outcome::ProviderError(code) => {
                let (s, a) = failure(&format!("{name} answered {code}"));
                (s, a, false)
            }
            Outcome::OtherService(_) => {
                let (s, a) = failure(&SignInFail::OtherService.reason(name));
                (s, a, false)
            }
            Outcome::TooManyRequests => {
                let (s, a) = failure("too many requests reached the sign-in");
                (s, a, false)
            }
        };
        if from_browser {
            // The listener answers the browser once this returns, then ends itself; close it
            // after that (bounded, in case the browser never reads the answer).
            let listener = self.take_listener();
            if let Some(listener) = listener {
                self.rt.spawn(async move {
                    let mut ended = listener.ended();
                    let _ = tokio::time::timeout(READ_TIMEOUT, ended.wait_for(|e| *e)).await;
                    listener.close().await;
                });
            }
        } else {
            self.close_listener().await;
        }
        self.ended(state, &audit).await;
        ok
    }

    /// Exchanges `callback`'s code for the credential to store. The Copy reason on failure.
    async fn exchange(&self, callback: Callback) -> Result<Credential, String> {
        let app = self.app.upgrade().ok_or_else(|| NOT_STORED.to_owned())?;
        let m = self.method;
        let name = self.provider.name;
        Ok(match m.result {
            OAuthResult::Key => {
                let answer = exchange_key(&app.auth_http, m, &callback.code, &self.verifier)
                    .await
                    .map_err(|e| e.reason(name))?;
                Credential::ApiKey { key: answer.key }
            }
            OAuthResult::Tokens => {
                let issued = callback.client_id.clone().unwrap_or_default();
                let answer = exchange_tokens(
                    &app.auth_http,
                    m,
                    &callback.code,
                    &self.verifier,
                    &issued,
                    &self.redirect_uri,
                )
                .await
                .map_err(|e| e.reason(name))?;
                let refresh = answer
                    .refresh
                    .ok_or_else(|| ExchangeError::NotUnderstood.reason(name))?;
                let now = i64::try_from(app.cfg.agent.clock.now_ms()).unwrap_or(i64::MAX);
                Credential::Oauth(OAuthCredential {
                    method: m.id.to_owned(),
                    access: answer.access,
                    refresh,
                    expires_ms: now.saturating_add(answer.expires_in.saturating_mul(1000)),
                    account: None,
                    scopes: Some(answer.scopes),
                    meta: Some(BTreeMap::from([("clientId".to_owned(), issued)])),
                })
            }
        })
    }

    /// Stores an exchanged credential: `Ok(false)` when a cancel came before the write. The Copy
    /// reason on failure.
    async fn store(&self, exchanged: Result<Credential, String>) -> Result<bool, String> {
        let credential = exchanged?;
        let app = self.app.upgrade().ok_or_else(|| NOT_STORED.to_owned())?;
        app.store_sign_in(self.provider, self.method, credential, || {
            self.cancelled.get().is_some()
        })
        .await
        .map_err(|e| {
            log::warn!(target: "pidroid::signin", "storing a sign-in: {e}");
            NOT_STORED.to_owned()
        })
    }

    /// Audits the end, publishes `state` and leaves the app's slot.
    async fn ended(&self, state: SignInState, outcome: &str) {
        let app = self.app.upgrade();
        if let Some(app) = &app {
            app.audit_sign_in(self.provider.id, self.method.id, outcome)
                .await;
        }
        log::info!(
            target: "pidroid::signin",
            "sign-in to {} ended: {}",
            self.provider.id,
            outcome
        );
        self.tx.send_replace(state);
        if let Some(app) = app {
            app.sign_in_ended(&self.id);
        }
    }

    fn take_listener(&self) -> Option<Listener> {
        self.listener
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
    }

    /// Closes the listener and every connection it accepted; the port is free on return.
    async fn close_listener(&self) {
        let listener = self.take_listener();
        if let Some(listener) = listener {
            listener.close().await;
        }
    }
}

/// The state and audit outcome of a sign-in ended by `stop`.
fn stopped(stop: Stop) -> (SignInState, String) {
    match stop {
        Stop::Cancelled => (SignInState::Cancelled, "cancelled".to_owned()),
        Stop::TimedOut => (SignInState::TimedOut, "timed_out".to_owned()),
        Stop::NoBrowser => failure("no browser"),
    }
}

/// The state and audit outcome of a failure for Copy `reason`.
fn failure(reason: &str) -> (SignInState, String) {
    (
        SignInState::Failed {
            reason: format!("{FAILED}{reason}"),
        },
        format!("failed: {reason}"),
    )
}

/// The authorize URL, from the table (`OA/openai-chatgpt.js` L204–217, `OA/openrouter.js`
/// L117–121), in upstream's parameter order.
fn authorize_url(
    p: &Params,
    challenge: &str,
    redirect_uri: &str,
    state: &Option<Zeroizing<String>>,
    nonce: &Option<Zeroizing<String>>,
) -> String {
    let m = p.method;
    let mut q = form_urlencoded::Serializer::new(String::new());
    match (state, nonce) {
        (Some(state), Some(nonce)) => {
            q.append_pair("client_id", &p.client_id);
            for (k, v) in m.extra_params {
                q.append_pair(k, v);
            }
            if let Some(id) = &p.install_id {
                q.append_pair("ext_agent_host_id", &format!("urn:uuid:{id}"));
            }
            q.append_pair("response_type", "code");
            q.append_pair("redirect_uri", redirect_uri);
            if let Some(r) = m.resource {
                q.append_pair("resource", r);
            }
            q.append_pair("scope", &m.scopes.join(" "));
            q.append_pair("state", state);
            q.append_pair("code_challenge", challenge);
            q.append_pair(
                "code_challenge_method",
                crate::providers::oauth::CODE_CHALLENGE_METHOD,
            );
            q.append_pair("nonce", nonce);
        }
        _ => {
            q.append_pair("callback_url", redirect_uri);
            q.append_pair("code_challenge", challenge);
            q.append_pair(
                "code_challenge_method",
                crate::providers::oauth::CODE_CHALLENGE_METHOD,
            );
        }
    }
    let mut url = rewritten(m.authorize_url, &p.rewrites);
    url.set_query(Some(&q.finish()));
    url.into()
}

/// `authorize` with its origin rewritten (test-hooks builds only; loopback targets only).
fn rewritten(authorize: &str, rewrites: &[(String, String)]) -> url::Url {
    let url = url::Url::parse(authorize).expect("a table authorize URL");
    #[cfg(feature = "test-hooks")]
    {
        let map = crate::egress::rewrites(rewrites.to_vec());
        if let Some(to) = map.get(&url.origin().ascii_serialization()) {
            let mut t = to.clone();
            t.set_path(url.path());
            return t;
        }
    }
    #[cfg(not(feature = "test-hooks"))]
    let _ = rewrites;
    url
}
