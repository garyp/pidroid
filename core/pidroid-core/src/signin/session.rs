//! One sign-in (spec "Sign-in session", C12–C14, C20; plan Task 6): its PKCE pair, `state`,
//! `nonce`, loopback listener, authorize URL, exchange, store and end.
//!
//! Its [`Target`] is a built-in provider's OAuth method (2h) or an MCP server (Phase 5 design
//! "The sign-in session"): an [`McpPlan`] from discovery and client identity. An MCP sign-in has
//! `state` but no `nonce`, listens on `/callback`, checks the RFC 9207 `iss` (D13), exchanges
//! the code at the discovered token endpoint through its own [`AuthHttp::discovered`] client
//! (preflight F30) and stores an `mcp_oauth` credential. Everything else is shared.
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
use super::listener::{
    check_callback, Callback, Complete, Expect, IssRule, Listener, Outcome, Reject,
};
use super::pkce::{ct_eq, pkce, random_token, uuid_v4};
use super::READ_TIMEOUT;
use crate::app::{App, AppError};
#[cfg(doc)]
use crate::egress::auth_http::AuthHttp;
use crate::egress::auth_http::{AuthBody, AuthScope};
use crate::mcp::oauth::discovery::{Discovered, SignInFail};
use crate::mcp::oauth::token::{parse_token_answer, TokenFail};
use crate::mcp::oauth::{McpPlan, MCP_OAUTH_METHOD};
use crate::providers::builtin::{BuiltinProvider, OAuthMethod, OAuthResult};
use crate::secrets::{Credential, OAuthCredential};

/// The paste fallback's refusal (Copy).
pub const NOT_THIS_SIGN_IN: &str = "Sign-in failed: the pasted address is not this sign-in's";
/// The prefix of every failure (Copy).
const FAILED: &str = "Sign-in failed: ";
/// Why a sign-in failed when its credential could not be stored (plan Task 6 decision: the Copy
/// list has no reason for it).
const NOT_STORED: &str = "the sign-in could not be stored";
/// An MCP sign-in's redirect path (design "The sign-in session" 1).
const MCP_CALLBACK: &str = "/callback";
/// An MCP sign-in's method label (plan Task 8).
const MCP_LABEL: &str = "Sign in";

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
    /// The provider's name, or the MCP server's.
    pub provider_name: String,
    /// The method row's label; `Sign in` for an MCP server.
    pub method_label: String,
    /// When the sign-in times out, in ms since the Unix epoch.
    pub expires_at_ms: i64,
    /// An MCP sign-in's authorize URL host, as a card shows hosts (punycode, an explicit port
    /// kept), for the confirm step (D8); `None` for a provider.
    pub auth_host: Option<String>,
}

impl fmt::Debug for SignInStart {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SignInStart")
            .field("id", &self.id)
            .field("url", &"<redacted>")
            .field("provider_name", &self.provider_name)
            .field("method_label", &self.method_label)
            .field("expires_at_ms", &self.expires_at_ms)
            .field("auth_host", &self.auth_host)
            .finish()
    }
}

/// What a sign-in is for.
#[derive(Debug, Clone)]
pub(crate) enum Target {
    /// A built-in provider's OAuth method (2h).
    Provider {
        provider: &'static BuiltinProvider,
        method: &'static OAuthMethod,
    },
    /// An MCP server, once discovery and client identity ran (Phase 5).
    Mcp(McpPlan),
}

impl Target {
    /// The name the pages, the states and the failures show: the provider's or the server's.
    fn name(&self) -> &str {
        match self {
            Self::Provider { provider, .. } => provider.name,
            Self::Mcp(plan) => &plan.server,
        }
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
    pub target: Target,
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

/// A sign-in's secrets and listener, bound before its target is complete: an MCP sign-in binds
/// before client identity, because DCR registers the listener's exact redirect URI (plan P10).
/// Dropping it closes the listener.
pub(crate) struct Bound {
    listener: Listener,
    /// The session, once it exists: the listener's completion reaches it through this.
    me: Arc<OnceLock<Weak<SignInSession>>>,
    /// The paste path's copy of the listener's [`Expect`].
    expect: Expect,
    verifier: Zeroizing<String>,
    challenge: String,
    state: Option<Zeroizing<String>>,
    nonce: Option<Zeroizing<String>>,
    /// OpenRouter's random redirect suffix.
    suffix: Option<String>,
}

impl Bound {
    /// The listener's port.
    pub(crate) fn port(&self) -> u16 {
        self.listener.port()
    }
}

impl fmt::Debug for Bound {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Bound")
            .field("listener", &self.listener)
            .field("expect", &self.expect)
            .finish_non_exhaustive()
    }
}

/// A running sign-in.
pub struct SignInSession {
    id: String,
    target: Target,
    /// An MCP sign-in's authorize URL host ([`SignInStart::auth_host`]).
    auth_host: Option<String>,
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
    /// Whether a stop (a cancel, the timeout, shutdown) took the claim. Set with the claim under
    /// this lock, so a later stop that finds the claim taken knows whether a stop's end is under
    /// way, and waits for it.
    stop_owns: Mutex<bool>,
    tx: watch::Sender<SignInState>,
    app: Weak<App>,
    /// The core runtime: every task of the session runs there.
    rt: tokio::runtime::Handle,
}

impl fmt::Debug for SignInSession {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut d = f.debug_struct("SignInSession");
        d.field("id", &self.id);
        match &self.target {
            Target::Provider { provider, method } => d
                .field("provider", &provider.id)
                .field("method", &method.id),
            Target::Mcp(plan) => d
                .field("server", &plan.server)
                .field("generation", &plan.generation)
                .field("auth_host", &self.auth_host),
        };
        d.field("verifier", &"<redacted>")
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
    /// A built-in provider's sign-in: generates its secrets, binds its listener and builds its
    /// authorize URL. A bind failure is returned as is. Call on the core runtime. An MCP sign-in
    /// binds first ([`Self::bind_mcp`]: DCR needs the port) and starts with
    /// [`Self::start_bound`]; it is refused here.
    pub(crate) async fn start(p: Params) -> std::io::Result<(Arc<Self>, SignInStart)> {
        let Target::Provider { provider, method } = &p.target else {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "an MCP sign-in binds with bind_mcp",
            ));
        };
        let siwc = method.client_id.is_some();
        let suffix = method.redirect.random_suffix.then(uuid_v4);
        let path = format!(
            "{}{}",
            method.redirect.path,
            suffix.as_deref().unwrap_or("")
        );
        let (state, nonce) = (siwc.then(random_token), siwc.then(random_token));
        let name = provider.name.to_owned();
        let bound = Self::bind(p.port, path, state, nonce, siwc, None, name, suffix).await?;
        Ok(Self::start_bound(bound, p))
    }

    /// Binds an MCP sign-in's listener on `port` (`0`: any) at `/callback`, expecting a fresh
    /// `state` and the `iss` rule; no `nonce` (this is not an OpenID Connect sign-in). Call on
    /// the core runtime.
    pub(crate) async fn bind_mcp(port: u16, server: &str, iss: IssRule) -> std::io::Result<Bound> {
        let path = MCP_CALLBACK.to_owned();
        let state = Some(random_token());
        Self::bind(
            port,
            path,
            state,
            None,
            false,
            Some(iss),
            server.to_owned(),
            None,
        )
        .await
    }

    /// Generates the PKCE pair and binds the listener at `path`, expecting `state`.
    #[allow(clippy::too_many_arguments)]
    async fn bind(
        port: u16,
        path: String,
        state: Option<Zeroizing<String>>,
        nonce: Option<Zeroizing<String>>,
        need_client_id: bool,
        iss: Option<IssRule>,
        name: String,
        suffix: Option<String>,
    ) -> std::io::Result<Bound> {
        let pair = pkce();
        let claimed = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let expect = || Expect {
            path: path.clone(),
            state: state.clone(),
            need_client_id,
            iss: iss.clone(),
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
        let listener = Listener::bind(port, for_listener, name, complete).await?;
        Ok(Bound {
            listener,
            me,
            expect: for_paste,
            verifier: pair.verifier,
            challenge: pair.challenge,
            state,
            nonce,
            suffix,
        })
    }

    /// The session over listener `b`, and its authorize URL. An MCP target's client must have
    /// been chosen for `b`'s port. Call on the core runtime.
    pub(crate) fn start_bound(b: Bound, p: Params) -> (Arc<Self>, SignInStart) {
        let port = b.listener.port();
        let (redirect_uri, url, auth_host, label) = match &p.target {
            Target::Provider { method, .. } => {
                let redirect_uri = method.redirect_uri(port, b.suffix.as_deref());
                let url =
                    authorize_url(&p, method, &b.challenge, &redirect_uri, &b.state, &b.nonce);
                (redirect_uri, url, None, method.label.to_owned())
            }
            Target::Mcp(plan) => {
                let redirect_uri = plan.client.redirect_uri.clone();
                let state = b.state.as_deref().map_or("", String::as_str);
                let (url, host) =
                    mcp_authorize_url(plan, &p.rewrites, &b.challenge, &redirect_uri, state);
                (redirect_uri, url, Some(host), MCP_LABEL.to_owned())
            }
        };
        let (tx, _) = watch::channel(SignInState::Waiting);
        let name = p.target.name().to_owned();
        let session = Arc::new(Self {
            id: uuid_v4(),
            target: p.target,
            auth_host: auth_host.clone(),
            verifier: b.verifier,
            state: b.state,
            nonce: b.nonce,
            expect: b.expect,
            port,
            redirect_uri,
            listener: Mutex::new(Some(b.listener)),
            cancelled: OnceLock::new(),
            stop_owns: Mutex::new(false),
            tx,
            app: p.app,
            rt: tokio::runtime::Handle::current(),
        });
        let _ = b.me.set(Arc::downgrade(&session));
        let ms = i64::try_from(p.timeout.as_millis()).unwrap_or(i64::MAX);
        let start = SignInStart {
            id: session.id.clone(),
            url,
            provider_name: name,
            method_label: label,
            expires_at_ms: p.now_ms.saturating_add(ms),
            auth_host,
        };
        (session, start)
    }

    /// Test-only: a session with the given secrets and no listener or app, for `Debug` checks.
    #[cfg(feature = "test-hooks")]
    pub fn debug_for_test(verifier: &str, state: &str, nonce: &str, path: &str) -> Arc<Self> {
        let b = crate::providers::builtin("openai").expect("the OpenAI row");
        let m = b.oauth_methods().next().expect("an OAuth method");
        Arc::new(Self {
            id: "test".into(),
            target: Target::Provider {
                provider: b,
                method: m,
            },
            auth_host: None,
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
            stop_owns: Mutex::new(false),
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

    /// An MCP sign-in's plan; `None` for a provider's.
    pub(crate) fn mcp_plan(&self) -> Option<&McpPlan> {
        match &self.target {
            Target::Mcp(plan) => Some(plan),
            Target::Provider { .. } => None,
        }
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
    ///
    /// A cancel that finds the claim taken by another stop returns once that stop has ended the
    /// sign-in (audited and published): shutdown right after a cancel (whose end runs on a task
    /// of its own) then leaves nothing writing behind it. A claim the exchange took is not
    /// waited for: the exchange still finishes on its own task.
    pub(crate) fn end(self: &Arc<Self>, stop: Stop) -> impl Future<Output = ()> + Send + 'static {
        let (owner, stop_owns) = {
            let mut stop_owns = self.stop_owns.lock().unwrap_or_else(|e| e.into_inner());
            let owner = self.expect.try_claim();
            if owner {
                *stop_owns = true;
            }
            (owner, *stop_owns)
        };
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
                    if stop_owns {
                        let mut rx = me.tx.subscribe();
                        let _ = rx.wait_for(SignInState::is_terminal).await;
                    }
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
        let name = self.target.name().to_owned();
        let stored = match self.target {
            Target::Provider { .. } => "ok",
            Target::Mcp(_) => "stored",
        };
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
                                provider: name.clone(),
                            },
                            stored.to_owned(),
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
                // An MCP authorization server is named by its host (Copy `<host> answered …`).
                let who = self.auth_host.as_deref().unwrap_or(&name);
                let (s, a) = failure(&format!("{who} answered {code}"));
                (s, a, false)
            }
            Outcome::OtherService(_) => {
                let (s, a) = failure(&SignInFail::OtherService.reason(&name));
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
        let (name, m) = match &self.target {
            Target::Provider { provider, method } => (provider.name, *method),
            Target::Mcp(plan) => return self.exchange_mcp(&app, plan, callback).await,
        };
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

    /// An MCP sign-in's exchange (design "The sign-in session" 4; `PMO/flow.js` L95–L125,
    /// L144–L151): the authorization code grant posted as a form to the discovered token
    /// endpoint, `client_id` in the body (a public client), through a new
    /// [`AuthHttp::discovered`] instance that allows only that endpoint's origin, so its budget
    /// starts now and not at discovery (preflight F30). The Copy reason on failure.
    async fn exchange_mcp(
        &self,
        app: &App,
        plan: &McpPlan,
        callback: Callback,
    ) -> Result<Credential, String> {
        let fail = |f: SignInFail| f.reason(&plan.server);
        let endpoint = &plan.discovered.metadata.token_endpoint;
        let origin = url::Url::parse(&plan.url)
            .map(|u| u.origin().ascii_serialization())
            .unwrap_or_default();
        let mut http = app.auth_http.discovered(AuthScope {
            server_origin: origin,
            local_network: plan.local_network,
        });
        http.allow(endpoint);
        let form = vec![
            ("grant_type", "authorization_code".to_owned()),
            ("code", callback.code.to_string()),
            ("code_verifier", self.verifier.to_string()),
            ("redirect_uri", self.redirect_uri.clone()),
            ("resource", plan.discovered.resource.clone()),
            ("client_id", plan.client.client_id.clone()),
        ];
        drop(callback);
        let answer = http
            .post(endpoint.as_str(), AuthBody::Form(form))
            .await
            .map_err(|e| fail(e.into()))?;
        let tokens = parse_token_answer(answer.status, &answer.body).map_err(|e| {
            fail(match e {
                TokenFail::OAuth(code) => SignInFail::Answered {
                    host: endpoint.host_str().unwrap_or_default().to_owned(),
                    code,
                },
                TokenFail::Http(status) => SignInFail::Http(status),
                TokenFail::NotUnderstood => SignInFail::NotUnderstood,
            })
        })?;
        drop(answer);
        let now = i64::try_from(app.cfg.agent.clock.now_ms()).unwrap_or(i64::MAX);
        // Without `expires_in` the token is renewed only after a 401 (`PMO/auth-provider.js`
        // L52–L54). `as` saturates a huge value.
        let expires_ms = match tokens.expires_in {
            Some(secs) => now.saturating_add((secs * 1000.0).ceil() as i64),
            None => i64::MAX,
        };
        // The granted scope, else the requested one (RFC 6749 §5.1; `PMO/flow.js` L156–L158).
        let scopes = tokens
            .scope
            .as_deref()
            .or(plan.discovered.scope.as_deref())
            .map(|s| s.split_whitespace().map(str::to_owned).collect());
        Ok(Credential::Oauth(OAuthCredential {
            method: MCP_OAUTH_METHOD.to_owned(),
            access: tokens.access,
            refresh: tokens
                .refresh
                .unwrap_or_else(|| Zeroizing::new(String::new())),
            expires_ms,
            account: None,
            scopes,
            meta: Some(plan.meta().to_map()),
        }))
    }

    /// Stores an exchanged credential: `Ok(false)` when a cancel came before the write. The Copy
    /// reason on failure.
    async fn store(&self, exchanged: Result<Credential, String>) -> Result<bool, String> {
        let credential = exchanged?;
        let app = self.app.upgrade().ok_or_else(|| NOT_STORED.to_owned())?;
        let cancelled = || self.cancelled.get().is_some();
        let stored = match &self.target {
            Target::Provider { provider, method } => {
                app.store_sign_in(provider, method, credential, cancelled)
                    .await
            }
            Target::Mcp(plan) => app.store_mcp_sign_in(plan, credential, cancelled).await,
        };
        stored.map_err(|e| {
            log::warn!(target: "pidroid::signin", "storing a sign-in: {e}");
            match e {
                // The user's text (an MCP server changed during the sign-in).
                AppError::Failed(reason) => reason,
                _ => NOT_STORED.to_owned(),
            }
        })
    }

    /// Audits the end, leaves the app's slot and publishes `state`: a watcher that sees the end
    /// finds the id unknown.
    async fn ended(&self, state: SignInState, outcome: &str) {
        let app = self.app.upgrade();
        if let Some(app) = &app {
            match &self.target {
                Target::Provider { provider, method } => {
                    app.audit_sign_in(provider.id, method.id, outcome).await
                }
                Target::Mcp(plan) => app.audit_mcp_sign_in(plan, outcome).await,
            }
        }
        let who = match &self.target {
            Target::Provider { provider, .. } => provider.id,
            Target::Mcp(plan) => plan.server.as_str(),
        };
        log::info!(target: "pidroid::signin", "sign-in to {who} ended: {outcome}");
        if let Some(app) = app {
            app.sign_in_ended(&self.id);
        }
        self.tx.send_replace(state);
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
    m: &OAuthMethod,
    challenge: &str,
    redirect_uri: &str,
    state: &Option<Zeroizing<String>>,
    nonce: &Option<Zeroizing<String>>,
) -> String {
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
    let table = url::Url::parse(m.authorize_url).expect("a table authorize URL");
    let mut url = rewritten(table, &p.rewrites);
    url.set_query(Some(&q.finish()));
    url.into()
}

/// The `iss` rule of an MCP sign-in (design "The `iss` check"): the issuer discovery recorded,
/// and whether its metadata says the authorization response carries `iss`.
pub(crate) fn iss_rule(discovered: &Discovered) -> IssRule {
    IssRule {
        expected: discovered.issuer.clone(),
        advertised: discovered.metadata.iss_supported,
    }
}

/// The parameters an MCP authorize URL sets; the endpoint's own query keeps its others.
const MCP_PARAMS: [&str; 9] = [
    "response_type",
    "client_id",
    "code_challenge",
    "code_challenge_method",
    "redirect_uri",
    "state",
    "scope",
    "prompt",
    "resource",
];

/// An MCP sign-in's authorize URL (`PMO/flow.js` L75–L93, in its order) and its host as a card
/// shows hosts: the metadata's `authorization_endpoint` with `response_type=code`,
/// `client_id`, the S256 challenge, `redirect_uri`, `state`, `scope` when one is requested,
/// `prompt=consent` when that scope holds `offline_access` (D11), and `resource`. No `nonce`.
fn mcp_authorize_url(
    plan: &McpPlan,
    rewrites: &[(String, String)],
    challenge: &str,
    redirect_uri: &str,
    state: &str,
) -> (String, String) {
    let endpoint = &plan.discovered.metadata.authorization_endpoint;
    let mut q = form_urlencoded::Serializer::new(String::new());
    // `URLSearchParams.set` replaces the endpoint's own value of a parameter it sets.
    for (k, v) in endpoint.query_pairs() {
        if !MCP_PARAMS.contains(&k.as_ref()) {
            q.append_pair(&k, &v);
        }
    }
    q.append_pair("response_type", "code");
    q.append_pair("client_id", &plan.client.client_id);
    q.append_pair("code_challenge", challenge);
    q.append_pair(
        "code_challenge_method",
        crate::providers::oauth::CODE_CHALLENGE_METHOD,
    );
    q.append_pair("redirect_uri", redirect_uri);
    q.append_pair("state", state);
    if let Some(scope) = &plan.discovered.scope {
        q.append_pair("scope", scope);
        if scope.split_whitespace().any(|s| s == "offline_access") {
            q.append_pair("prompt", "consent");
        }
    }
    q.append_pair("resource", &plan.discovered.resource);
    let mut url = rewritten(endpoint.clone(), rewrites);
    url.set_query(Some(&q.finish()));
    url.set_fragment(None);
    (url.into(), shown_host(endpoint))
}

/// `url`'s host as an approval card names it: ASCII (punycode for any non-ASCII name, so a
/// mixed-script look-alike shows as `xn--…`), then `:<port>` when the URL gives a port that is
/// not the scheme's default. The stored sign-in keeps it ([`crate::mcp::oauth::McpMeta`]).
pub(crate) fn shown_host(url: &url::Url) -> String {
    let host = url.host_str().unwrap_or_default();
    match url.port() {
        Some(port) => format!("{host}:{port}"),
        None => host.to_owned(),
    }
}

/// `url` with its origin rewritten (test-hooks builds only; loopback targets only).
fn rewritten(url: url::Url, rewrites: &[(String, String)]) -> url::Url {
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
