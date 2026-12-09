//! Settings → Providers sign-in (plan 2h Task 6, Decision 14; spec "Sign-in session", C13, C14,
//! C17): the `App` calls that start, watch, finish and cancel a sign-in
//! ([`crate::signin::session`]), and its store. Settings → MCP servers signs in to a server
//! through the same session (Phase 5 design "The sign-in session", plan Task 8):
//! [`App::start_mcp_sign_in`], [`App::cancel_mcp_sign_in_start`] and
//! [`App::sign_out_mcp_server`]; watch, finish and cancel are shared.
//!
//! One sign-in runs at a time (C14): a start ends the running one first. The credential is
//! stored only when a sign-in succeeds, replacing whatever the provider had, under `boot_lock`
//! as [`App::set_provider_key`] stores a key: through the running agent (applied live) or the
//! data directory's store, after which a stopped core boots (Review Focus 4). Every audit row
//! and the install id go through the current policy store ([`McpKeys::policy`], F2).

use std::sync::Arc;

use tokio::sync::watch;

use crate::agent::AgentError;
use crate::app::{App, AppError, AppStatus, McpKeys};
use crate::egress::auth_http::AuthScope;
use crate::mcp::oauth::client::{choose_client, reusable_port};
use crate::mcp::oauth::discovery::{discover, SignInFail};
use crate::mcp::oauth::{McpMeta, McpPlan};
use crate::mcp::{self, McpAuth, McpError, McpServer, McpStore};
use crate::policy::{AuditEvent, AuditKind, AuditSink as _, PolicyStore};
use crate::providers::builtin::{AuthMethod, BuiltinProvider, OAuthMethod, RedirectPort};
use crate::providers::custom::CustomStore;
use crate::providers::{builtin, method_binding};
use crate::secrets::Credential;
use crate::signin::install_id;
use crate::signin::listener::IssRule;
use crate::signin::session::{
    Bound, Params, SignInSession, SignInStart, SignInState, Stop, Target,
};

/// How often a busy fixed port is tried in all, [`BIND_RETRY`] apart (about 1 s).
const BIND_TRIES: u32 = 10;
const BIND_RETRY: std::time::Duration = std::time::Duration::from_millis(100);

impl App {
    /// Starts signing in to built-in `provider` with its OAuth method `method`, ending any
    /// running sign-in first (C14). Binds the loopback listener (the method's fixed port, else
    /// any) and returns the authorize URL for Kotlin to open; the URL is never logged. `invalid`
    /// for an unknown provider or a method the row does not list as OAuth. A fixed port another
    /// app holds fails with `Sign-in failed: port <p> is in use by another app; close it and
    /// try again`.
    pub async fn start_sign_in(
        self: &Arc<Self>,
        provider: &str,
        method: &str,
    ) -> Result<SignInStart, AppError> {
        let b = builtin(provider).ok_or_else(|| {
            AppError::Invalid(format!(
                "No provider is named {}",
                crate::mcp::config::shown(provider)
            ))
        })?;
        let m = match b.method(method) {
            Some(AuthMethod::OAuth(m)) => m,
            _ => {
                return Err(AppError::Invalid(format!(
                    "{} has no sign-in method {}",
                    b.name,
                    crate::mcp::config::shown(method)
                )))
            }
        };
        // C14: a new start ends a running one, an MCP start still discovering included (review
        // I3), so this never waits behind its discovery.
        self.cancel_mcp_sign_in_start();
        let _start = self.sign_in_start.lock().await;
        self.end_sign_in().await;
        let install_id = match m.client_id {
            Some(_) => Some(self.with_policy(install_id).await??),
            None => None,
        };
        let own = match m.redirect.port {
            RedirectPort::Fixed(p) => p,
            RedirectPort::Any => 0,
        };
        let port = self.cfg.sign_in_port(own);
        let timeout = self.cfg.sign_in_timeout();
        let params = Params {
            target: Target::Provider {
                provider: b,
                method: m,
            },
            port,
            client_id: self.cfg.sign_in_client_id(),
            install_id,
            timeout,
            rewrites: self.cfg.agent.origin_rewrites.clone(),
            now_ms: i64::try_from(self.cfg.agent.clock.now_ms()).unwrap_or(i64::MAX),
            app: self.me.clone(),
        };
        // A fixed port may still be closing after a sign-in that just ended through the browser
        // (its listener closes once the page is written): try again briefly before calling it
        // busy (fix round 1 ruling).
        let mut tries = 1;
        let started = loop {
            match SignInSession::start(params.clone()).await {
                Err(_) if port != 0 && tries < BIND_TRIES => {
                    tries += 1;
                    tokio::time::sleep(BIND_RETRY).await;
                }
                other => break other,
            }
        };
        let (session, start) = started.map_err(|e| {
            log::warn!(target: "pidroid::signin", "binding the sign-in listener on port {port}: {e}");
            AppError::Failed(if port == 0 {
                "Sign-in failed: the network failed".to_owned()
            } else {
                format!("Sign-in failed: port {port} is in use by another app; close it and try again")
            })
        })?;
        *self.sign_in.lock().unwrap_or_else(|e| e.into_inner()) = Some(session.clone());
        self.audit_sign_in(b.id, m.id, "started").await;
        session.arm_timeout(timeout);
        log::info!(target: "pidroid::signin", "sign-in to {} started ({})", b.id, m.id);
        Ok(start)
    }

    /// The running sign-in `id`'s state, now and on every change. `invalid` for an id that is
    /// unknown or has ended.
    pub fn watch_sign_in(&self, id: &str) -> Result<watch::Receiver<SignInState>, AppError> {
        Ok(self.sign_in_session(id)?.watch())
    }

    /// The paste fallback (C13): completes sign-in `id` with the address the browser ended on.
    /// `Sign-in failed: the pasted address is not this sign-in's` when it is not this sign-in's
    /// redirect (the sign-in keeps waiting); otherwise it returns once the sign-in has ended,
    /// and [`App::watch_sign_in`] tells how.
    pub async fn finish_sign_in(&self, id: &str, callback_url: &str) -> Result<(), AppError> {
        self.sign_in_session(id)?
            .finish(callback_url)
            .await
            .map_err(AppError::Failed)
    }

    /// Cancels sign-in `id` (`no_browser`: Kotlin could not open the URL, which fails it with
    /// `Sign-in failed: no browser`). Nothing for an unknown or ended id. An exchange already
    /// sent still finishes, but its result is not stored (rulings, I1).
    pub fn cancel_sign_in(&self, id: &str, no_browser: bool) {
        if let Ok(session) = self.sign_in_session(id) {
            session.cancel(no_browser);
        }
    }

    /// Ends the running sign-in, if any, as cancelled (a new start, shutdown): its listener is
    /// closed when this returns.
    ///
    /// The end runs on a task of its own, and the session stays in the slot until it has ended
    /// ([`App::sign_in_ended`]): a caller dropped halfway (an MCP start cancelled while it ends
    /// the running sign-in, review I1) leaves the end to finish, and shutdown's own call still
    /// finds the session and waits for that end.
    pub(crate) async fn end_sign_in(&self) {
        let session = self
            .sign_in
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        if let Some(session) = session {
            let _ = tokio::spawn(session.end(Stop::Cancelled)).await;
        }
    }

    /// Sign-in `id` ended: it leaves the slot (if it is still there).
    pub(crate) fn sign_in_ended(&self, id: &str) {
        let gone = {
            let mut slot = self.sign_in.lock().unwrap_or_else(|e| e.into_inner());
            match slot.as_ref() {
                Some(s) if s.id() == id => slot.take(),
                _ => None,
            }
        };
        drop(gone);
    }

    /// Stores a successful sign-in's `credential` as provider `b`'s, for method `m`, in place of
    /// any credential it had (C14), as [`App::set_provider_key`] stores a key: applied live to a
    /// running agent; otherwise the stopped core boots, unless the app is paused (shut down,
    /// or stopped by the user).
    ///
    /// `cancelled` is the sign-in session's cancel, read right before the write with no `.await`
    /// between: a sign-in cancelled by then stores nothing and this returns `Ok(false)`. A cancel
    /// after it is too late (rulings 11). `Ok(true)`: the credential was stored.
    pub(crate) async fn store_sign_in(
        self: &Arc<Self>,
        b: &'static BuiltinProvider,
        m: &'static OAuthMethod,
        credential: Credential,
        cancelled: impl FnOnce() -> bool,
    ) -> Result<bool, AppError> {
        let boot = {
            let _boot = self.boot_lock.lock().await;
            if !self.clear_failed().await {
                return Err(AgentError::CloseTimeout(
                    "failed agent still busy; sign-in not stored".into(),
                )
                .into());
            }
            let boot = {
                let slot = self.agent.read().await;
                let keys = McpKeys::of(slot.as_ref(), &self.cfg.agent)?;
                let customs = CustomStore::open(&self.config_dir())?;
                let binding = method_binding(b, m.id).ok_or_else(|| {
                    AppError::Invalid(format!("{} has no sign-in method {}", b.name, m.id))
                })?;
                // No `.await` between this check and the write.
                if cancelled() {
                    return Ok(false);
                }
                keys.put_credential(binding, credential)?;
                self.apply(slot.as_ref(), &customs, &keys).await?;
                slot.is_none() && self.status() != AppStatus::Paused
            };
            if boot {
                self.boot_locked().await;
            }
            boot
        };
        if boot {
            self.wake();
        }
        Ok(true)
    }

    /// Test-only: holds `boot_lock` from the call until `release` is notified, telling `locked`
    /// once it is held.
    #[cfg(feature = "test-hooks")]
    pub async fn debug_hold_boot_lock(
        &self,
        locked: Arc<tokio::sync::Notify>,
        release: Arc<tokio::sync::Notify>,
    ) {
        let _boot = self.boot_lock.lock().await;
        locked.notify_one();
        release.notified().await;
    }

    /// Records a `SignIn` audit row (Decision 15) through the current policy store (F2). A
    /// failure is logged.
    pub(crate) async fn audit_sign_in(&self, provider: &str, method: &str, outcome: &str) {
        let event = AuditEvent {
            ext: None,
            kind: AuditKind::SignIn {
                provider: provider.to_owned(),
                method: method.to_owned(),
                outcome: outcome.to_owned(),
            },
        };
        if let Err(e) = self.with_policy(|p| p.record(event)).await {
            log::error!(target: "pidroid::signin", "sign-in audit row lost: {e}");
        }
    }

    /// Runs `f` on the current policy store ([`McpKeys::policy`]) under `boot_lock`.
    async fn with_policy<T>(&self, f: impl FnOnce(&PolicyStore) -> T) -> Result<T, AppError> {
        let _boot = self.boot_lock.lock().await;
        let slot = self.agent.read().await;
        let keys = McpKeys::of(slot.as_ref(), &self.cfg.agent)?;
        Ok(f(keys.policy()))
    }

    /// The running sign-in `id`.
    fn sign_in_session(&self, id: &str) -> Result<Arc<SignInSession>, AppError> {
        self.sign_in
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .filter(|s| s.id() == id)
            .cloned()
            .ok_or_else(|| AppError::Invalid("No sign-in is running with that id".into()))
    }
}

/// The text of a sign-in start cancelled before its session existed (P8; 2h's snackbar).
const START_CANCELLED: &str = "Sign-in cancelled.";

/// `Sign-in failed: <reason>` for server `server`, or [`START_CANCELLED`].
fn start_failed(server: &str, f: SignInFail) -> AppError {
    AppError::Failed(match f {
        SignInFail::Cancelled => START_CANCELLED.to_owned(),
        f => format!("Sign-in failed: {}", f.reason(server)),
    })
}

/// Settings → MCP servers sign-in (Phase 5 design "The sign-in session", D8, P6, P8, P10).
impl App {
    /// Starts signing in to MCP server `server` (one whose `auth` is `oauth` or `null`), ending
    /// any running sign-in first (C14), under the same `sign_in_start` lock as a provider's. In
    /// order: the stored client and the server's "On my local network" are read; discovery
    /// runs; the listener binds `127.0.0.1:<the stored DCR client's port, else any>` (a busy
    /// reused port falls back to any once); the client is chosen; the session takes a fresh PKCE
    /// pair and `state`, expects the discovered issuer's `iss`, and its timeout is armed. The
    /// start is audited `started`.
    ///
    /// [`App::cancel_mcp_sign_in_start`], a later MCP start or a provider start ends it before
    /// the session exists with `Sign-in cancelled.`; a failure is `Sign-in failed: <reason>` (design Copy). `invalid` for
    /// an unknown server or one that does not sign in. The URL is never logged.
    pub async fn start_mcp_sign_in(
        self: &Arc<Self>,
        server: &str,
    ) -> Result<SignInStart, AppError> {
        let cancel = Arc::new(tokio::sync::Notify::new());
        // C14: a start still discovering ends with `Sign-in cancelled.` (review I3); its
        // handle is replaced in one step, so every running start stays cancellable.
        let earlier = self
            .mcp_start_cancel
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .replace(cancel.clone());
        if let Some(earlier) = earlier {
            earlier.notify_one();
        }
        let cancelled = || AppError::Failed(START_CANCELLED.into());
        let started = async {
            let _start = tokio::select! {
                biased;
                () = cancel.notified() => return Err(cancelled()),
                g = self.sign_in_start.lock() => g,
            };
            let (bound, params) = tokio::select! {
                biased;
                () = cancel.notified() => return Err(cancelled()),
                r = self.prepare_mcp_sign_in(server) => r?,
            };
            if !self.mcp_start_is(&cancel, false) {
                return Err(cancelled());
            }
            let start = self.begin_mcp_sign_in(bound, params).await;
            // A cancel (or a later start, or shutdown) that came while the session began ends
            // it here (review M2): from the slot's clearing on, a cancel goes through
            // `cancel_sign_in` with the id this returns.
            if !self.mcp_start_is(&cancel, true) {
                self.cancel_sign_in(&start.id, false);
                return Err(cancelled());
            }
            Ok(start)
        }
        .await;
        self.mcp_start_is(&cancel, true);
        started
    }

    /// Whether `cancel` is still the running MCP start's handle (no cancel, later start or
    /// shutdown took it); with `clear`, the slot is then emptied.
    fn mcp_start_is(&self, cancel: &Arc<tokio::sync::Notify>, clear: bool) -> bool {
        let mut slot = self
            .mcp_start_cancel
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let ours = slot.as_ref().is_some_and(|c| Arc::ptr_eq(c, cancel));
        if ours && clear {
            *slot = None;
        }
        ours
    }

    /// Cancels an MCP sign-in start still finding the server's sign-in page or registering
    /// (P8): it returns `Sign-in cancelled.` and binds nothing more. Nothing when none runs; a
    /// started sign-in is cancelled with [`App::cancel_sign_in`].
    pub fn cancel_mcp_sign_in_start(&self) {
        let cancel = self
            .mcp_start_cancel
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        if let Some(cancel) = cancel {
            cancel.notify_one();
        }
    }

    /// Signs out of MCP server `server` (an `oauth` server): its credential `mcp-<server>` is
    /// deleted, `auth` stays `oauth`, its generation bumps (D17) and a running agent is told.
    /// `invalid` for an unknown server or one that does not sign in.
    pub async fn sign_out_mcp_server(&self, server: &str) -> Result<(), AppError> {
        let _boot = self.boot_lock.lock().await;
        let slot = self.agent.read().await;
        let keys = McpKeys::of(slot.as_ref(), &self.cfg.agent)?;
        let store = McpStore::open(&self.config_dir())?;
        let s = known_server(&store, server)?;
        if !matches!(s.auth, Some(McpAuth::OAuth { .. })) {
            return Err(McpError::Invalid(format!("{} does not sign in", s.name)).into());
        }
        keys.remove_token(&mcp::secret_name(&s.name))?;
        self.mcp_state.bump_auth(&s.name, None);
        self.mcp_changed(slot.as_ref()).await;
        self.publish_mcp(&store, &keys)?;
        log::info!(target: "pidroid::signin", "signed out of MCP server {}", s.name);
        Ok(())
    }

    /// A start's steps up to the client (cancellable): the running sign-in ended, discovery,
    /// the listener and the client.
    async fn prepare_mcp_sign_in(
        self: &Arc<Self>,
        server: &str,
    ) -> Result<(Bound, Params), AppError> {
        self.end_sign_in().await;
        let (s, stored, granted) = self.mcp_sign_in_server(server).await?;
        let name = s.name.clone();
        let fail = |f: SignInFail| start_failed(&name, f);
        let url = s
            .url
            .as_deref()
            .and_then(|u| url::Url::parse(u).ok())
            .ok_or(SignInFail::NotContacted)
            .map_err(fail)?;
        let generation = self.mcp_state.generation(&name);
        // Discovery and registration share one client and its budget (F30).
        let mut http = self.auth_http.discovered(AuthScope {
            server_origin: url.origin().ascii_serialization(),
            local_network: s.local_network,
        });
        // The challenge egress recorded for this generation (its PRM URL and scope), and for a
        // 403 `insufficient_scope` the scope granted so far: a step-up asks for both
        // (`SPEC/index.mdx` L399–L419).
        let challenge = self
            .mcp_state
            .challenge(&name)
            .filter(|c| c.generation == generation);
        let step_up_from = challenge
            .as_ref()
            .filter(|c| c.status == 403)
            .and(granted.as_deref());
        let discovered = discover(
            &mut http,
            &url,
            challenge.as_ref().map(|c| &c.challenge),
            step_up_from,
        )
        .await
        .map_err(fail)?;
        let rule = IssRule {
            expected: discovered.issuer.clone(),
            advertised: discovered.metadata.iss_supported,
        };
        // P10: the listener binds before DCR, which registers its exact redirect URI.
        let reuse = reusable_port(stored.as_ref(), &discovered.issuer);
        let bound = match SignInSession::bind_mcp(reuse.unwrap_or(0), &name, rule.clone()).await {
            Err(e) if reuse.is_some() => {
                log::info!(target: "pidroid::signin", "the stored client's port is busy ({e}); binding any");
                SignInSession::bind_mcp(0, &name, rule).await
            }
            other => other,
        }
        .map_err(|e| {
            log::warn!(target: "pidroid::signin", "binding the MCP sign-in listener: {e}");
            AppError::Failed("Sign-in failed: the network failed".into())
        })?;
        let preset = match &s.auth {
            Some(McpAuth::OAuth { client_id }) => client_id.as_deref(),
            _ => None,
        };
        let cimd = self.cfg.mcp_cimd_url();
        let client = choose_client(
            &http,
            &discovered,
            preset,
            cimd.as_deref(),
            stored.as_ref(),
            bound.port(),
        )
        .await
        .map_err(fail)?;
        let plan = McpPlan {
            server: name,
            url: url.into(),
            local_network: s.local_network,
            generation,
            discovered,
            client,
        };
        let params = Params {
            port: bound.port(),
            target: Target::Mcp(plan),
            client_id: String::new(),
            install_id: None,
            timeout: self.cfg.sign_in_timeout(),
            rewrites: self.cfg.agent.origin_rewrites.clone(),
            now_ms: i64::try_from(self.cfg.agent.clock.now_ms()).unwrap_or(i64::MAX),
            app: self.me.clone(),
        };
        Ok((bound, params))
    }

    /// The session over `bound`, in the app's slot, audited `started`, its timeout armed.
    async fn begin_mcp_sign_in(self: &Arc<Self>, bound: Bound, params: Params) -> SignInStart {
        let timeout = params.timeout;
        let (session, start) = SignInSession::start_bound(bound, params);
        *self.sign_in.lock().unwrap_or_else(|e| e.into_inner()) = Some(session.clone());
        if let Some(plan) = session.mcp_plan() {
            self.audit_mcp_sign_in(plan, "started").await;
            log::info!(target: "pidroid::signin", "sign-in to MCP server {} started", plan.server);
        }
        session.arm_timeout(timeout);
        start
    }

    /// Server `server` as `mcp.json` holds it, when it may sign in (`auth` `oauth` or `null`),
    /// what its stored sign-in says of its client, and the scope it was granted, read under
    /// `boot_lock`.
    async fn mcp_sign_in_server(
        &self,
        server: &str,
    ) -> Result<(McpServer, Option<McpMeta>, Option<String>), AppError> {
        let _boot = self.boot_lock.lock().await;
        let slot = self.agent.read().await;
        let keys = McpKeys::of(slot.as_ref(), &self.cfg.agent)?;
        let store = McpStore::open(&self.config_dir())?;
        let s = known_server(&store, server)?;
        if !matches!(s.auth, None | Some(McpAuth::OAuth { .. })) {
            return Err(McpError::Invalid(format!("{} does not sign in", s.name)).into());
        }
        let secret = mcp::secret_name(&s.name);
        let stored = keys.mcp_meta(&secret);
        let granted = keys.mcp_scope(&secret);
        Ok((s, stored, granted))
    }

    /// Stores an MCP sign-in's `credential` as server `plan.server`'s (design "The sign-in
    /// session" 5), in place of its old one, applied live to a running agent or written to the
    /// data directory's store (no agent is started: Review Focus 4). The server must still have
    /// the URL and client the sign-in used, else nothing is stored (an error). Under
    /// `McpState::lock_store`, `auth: null` becomes `oauth` before the credential is written
    /// (preflight F6: not a save, so the grants and the read-only opt-in stay). Then the
    /// generation bumps (D17), the server is `SignedIn` and its `McpSignInNeeded` notice is
    /// dismissed, a running agent is told and Settings is published.
    ///
    /// The server must still be as the sign-in found it: its URL, its client and its generation
    /// (any save of its auth, URL or reach, or a sign-out, bumps it). Else `Failed("<name> changed
    /// during the sign-in")`, which the session shows as its reason.
    ///
    /// `cancelled` is read right before the writes with no `.await` between: `Ok(false)`, nothing
    /// stored. `Ok(true)`: stored.
    pub(crate) async fn store_mcp_sign_in(
        &self,
        plan: &McpPlan,
        credential: Credential,
        cancelled: impl FnOnce() -> bool,
    ) -> Result<bool, AppError> {
        let _boot = self.boot_lock.lock().await;
        let slot = self.agent.read().await;
        let keys = McpKeys::of(slot.as_ref(), &self.cfg.agent)?;
        let store = {
            let _store_lock = self.mcp_state.lock_store();
            let mut store = McpStore::open(&self.config_dir())?;
            let s = known_server(&store, &plan.server)?;
            let same_client = match &s.auth {
                None => plan.preset().is_none(),
                Some(McpAuth::OAuth { client_id }) => client_id.as_deref() == plan.preset(),
                Some(_) => false,
            };
            // Any save that changes the server's auth, URL or reach (or a sign-out) bumps its
            // generation under this lock (`McpState::forget`, `bump_auth`): the user's choice
            // made while the sign-in was in the browser wins (review I1).
            if s.url.as_deref() != Some(plan.url.as_str())
                || !same_client
                || self.mcp_state.generation(&plan.server) != plan.generation
            {
                return Err(AppError::Failed(format!(
                    "{} changed during the sign-in",
                    s.name
                )));
            }
            let binding = mcp::binding(&McpServer {
                auth: Some(McpAuth::OAuth { client_id: None }),
                ..s
            })
            .ok_or_else(|| AppError::Invalid("The server has no address".into()))?;
            // No `.await` between this check and the writes.
            if cancelled() {
                return Ok(false);
            }
            store.sign_in_stored(&plan.server)?;
            keys.put_credential(binding, credential)?;
            store
        };
        // The server's auth kind (`null` → `oauth`) reaches `McpState` before the new
        // generation, so no 401 under that generation is read as an `auth: null` server's
        // (review I1); the bump and `SignedIn` are one step.
        self.apply_servers(&store.servers());
        self.mcp_state
            .bump_auth(&plan.server, Some(mcp::McpAuthState::SignedIn));
        if let Err(e) = self
            .mcp_state
            .dismiss_sign_in_notices(keys.policy(), &plan.server)
        {
            log::warn!(target: "pidroid::signin", "{}: could not dismiss the sign-in notice: {e}", plan.server);
        }
        self.mcp_changed(slot.as_ref()).await;
        self.publish_mcp(&store, &keys)?;
        Ok(true)
    }

    /// Records an `McpSignIn` audit row (P14) through the current policy store (F2). A failure
    /// is logged.
    pub(crate) async fn audit_mcp_sign_in(&self, plan: &McpPlan, outcome: &str) {
        let issuer_host = url::Url::parse(&plan.discovered.issuer)
            .ok()
            .and_then(|u| u.host_str().map(str::to_owned))
            .unwrap_or_default();
        let event = AuditEvent {
            ext: None,
            kind: AuditKind::McpSignIn {
                server: plan.server.clone(),
                outcome: outcome.to_owned(),
                issuer_host,
            },
        };
        if let Err(e) = self.with_policy(|p| p.record(event)).await {
            log::error!(target: "pidroid::signin", "MCP sign-in audit row lost: {e}");
        }
    }
}

/// Server `name` in `store`, else `invalid`.
fn known_server(store: &McpStore, name: &str) -> Result<McpServer, AppError> {
    store.get(name).cloned().ok_or_else(|| {
        McpError::Invalid(format!("No server is named {}", mcp::config::shown(name))).into()
    })
}
