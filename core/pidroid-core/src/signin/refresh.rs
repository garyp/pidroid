//! Renewing a sign-in's tokens inside egress (spec "Refresh inside egress", C5; 2g C20 item 4;
//! plan Decision 3; pre-flight F1, F2, F3, F14).
//!
//! Egress asks the [`Refresher`] ([`TokenSource`]) for the access token of every ChatGPT
//! placeholder it substitutes. The refresher opens the stored entry each time, so there is no
//! expiry cache to keep coherent:
//! - an entry with no refresh token is refused `sign_in_expired`: a built-in provider's sign-in
//!   always stores one, so it has no other way to renew. (The store counts only an entry with no
//!   access token as expired, Phase 5 D16: an MCP sign-in may have no refresh token.)
//! - a token with more than [`REFRESH_MARGIN_MS`] left is returned as it is;
//! - otherwise the provider's lock is taken (one refresh per provider at a time), the entry is
//!   read again, and, unless another request renewed it meanwhile or the provider is backing off,
//!   the refresh grant is posted.
//!
//! **A refresh that has been sent always completes** (C5, UPCL L391). It runs as a task on the
//! core (App) runtime (F3), holding the provider's lock, and it stores its own result, so a
//! request dropped meanwhile, or an agent closed meanwhile (whose egress runtime is dropped),
//! does not lose a rotated refresh token. [`AuthHttp`]'s pooled connections live on that one
//! runtime too.
//!
//! **The store decides** (F1, Review Focus 3): the result is written with
//! [`SecretStore::replace_if`], only while the stored entry still holds the refresh token that
//! was renewed, under the store's write lock. A sign-out or a new sign-in that lands meanwhile
//! wins, and the request then gets whatever is stored now.
//!
//! An `invalid_grant` answer stores the expired shape (C20). Any other failure (a network
//! failure, a timeout, a 5xx, an answer not understood or without the required scope, F14)
//! refuses only this request, `sign_in_refresh_failed`, and that provider's refreshes back off
//! for [`REFRESH_BACKOFF`]; the sign-in stays `Signed in`.
//!
//! Each write is audited `SignInRefresh` through the agent's policy store (F2), and each failure
//! too; a row never holds a token. Tokens are [`Zeroizing`] and never logged.
//!
//! **An MCP server's sign-in** (Phase 5 Task 10; design "Refresh inside egress", D12, P5) is the
//! secret `mcp-<server>` with method `mcp_oauth` ([`TokenKind::Mcp`]). It renews the same way,
//! under the same per-secret lock and with the same "sent, then completes" rule, with these
//! differences:
//! - its margin is [`MCP_REFRESH_MARGIN_MS`] (30 s), and a token without a known expiry
//!   (`expires_ms == i64::MAX`) is never renewed early: a 401 renews it ([`Refresher::force_mcp`]);
//! - a sign-in without a refresh token is used as it is until the server refuses it (D16): the
//!   store gives egress its access token, and this refresher returns it, so the two agree;
//! - the refresh grant goes only to the token endpoint stored in its `meta`, through a new
//!   [`AuthHttp::discovered`] client that allows only that endpoint's origin (preflight F30), with
//!   the stored `client_id` and `resource`; there is no new discovery;
//! - `invalid_grant` stores the expired shape with its `meta`; `invalid_client` and
//!   `unauthorized_client` store it without a DCR client's `clientId`, `registration` and
//!   `redirectUri`, so the next sign-in registers again (P5). Each sets the server
//!   `NeedsSignIn(SignInAgain)` (with a new generation and its notice) and refuses the request
//!   `mcp_sign_in_needed`; any other failure refuses it `mcp_sign_in_refresh_failed` and backs
//!   off for [`REFRESH_BACKOFF`];
//! - each is audited `McpSignInRefresh { server, outcome, issuer_host }`.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, Weak};

use futures::future::BoxFuture;
use futures::FutureExt as _;
use tokio::sync::OwnedMutexGuard;
use zeroize::Zeroizing;

use sha2::Digest as _;

use super::exchange::refresh_tokens;
use crate::broker::Clock;
use crate::egress::auth_http::{AuthBody, AuthHttp, AuthScope};
use crate::egress::{EgressError, SecretBinding, TokenKind, TokenSource};
use crate::mcp::oauth::discovery::SignInFail;
use crate::mcp::oauth::token::{parse_token_answer, refresh_form, TokenFail};
use crate::mcp::oauth::{McpMeta, Registration, MCP_OAUTH_METHOD};
use crate::mcp::{McpAuthState, McpNeed, McpState};
use crate::policy::{AuditEvent, AuditKind, AuditSink as _, PolicyStore};
use crate::providers::builtin::{BuiltinProvider, OAuthMethod};
use crate::providers::oauth::{REFRESH_BACKOFF, REFRESH_MARGIN_MS};
use crate::secrets::{Credential, OAuthCredential, SecretStore};

const LOG: &str = "pidroid::signin";
/// The `meta` key of the client id the provider issued at sign-in.
const CLIENT_ID: &str = "clientId";
/// The `meta` keys of an MCP sign-in's client, dropped with a DCR client the authorization server
/// no longer knows (P5).
const DCR_CLIENT_KEYS: [&str; 3] = ["clientId", "registration", "redirectUri"];

/// How long before its expiry an MCP sign-in's access token is renewed (D12): pi-mcp's
/// `REFRESH_SKEW_MS` (`PMO/auth-provider.js` L11). Built-in providers keep [`REFRESH_MARGIN_MS`].
pub const MCP_REFRESH_MARGIN_MS: i64 = 30_000;

/// What [`Refresher::force_mcp`] did (for `mcp_unauthorized`, Task 11).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ForceOutcome {
    /// The tokens were renewed: the stored access token is a new one.
    Renewed,
    /// The stored access token is not the one the server refused (another request renewed it,
    /// or the user signed in again meanwhile): nothing was sent.
    AlreadyNewer,
    /// There is no refresh token, or no usable sign-in: nothing was sent.
    NoRefresh,
    /// The authorization server refused the renewal for good: the expired shape is stored and
    /// the server needs a new sign-in.
    Refused,
    /// The refused access token is the one an earlier forced renewal stored
    /// ([`crate::mcp::McpState::forced`]): the server refuses fresh tokens, so another renewal
    /// would not help. Nothing was sent.
    Repeated,
}

/// What a sent MCP refresh came to.
enum McpSent {
    /// Stored; the new access token.
    Renewed(Zeroizing<String>),
    /// A sign-out or a new sign-in landed meanwhile: what is stored now stands.
    Replaced,
    /// Refused for good: the expired shape is stored.
    Refused,
    /// Only this request fails (`mcp_sign_in_refresh_failed`, or a storage error).
    Failed(EgressError),
}

/// A provider's refresh state, behind its lock.
#[derive(Default)]
struct Backoff {
    /// No refresh is sent before this (clock ms); 0: none pending.
    until_ms: u64,
    /// The Copy reason of the failure that started the backoff.
    reason: String,
}

/// The [`TokenSource`] of an agent's egress (C5).
pub struct Refresher {
    me: Weak<Refresher>,
    store: Arc<SecretStore>,
    http: Arc<AuthHttp>,
    policy: Arc<PolicyStore>,
    clock: Arc<dyn Clock>,
    core: tokio::runtime::Handle,
    on_change: Arc<dyn Fn() + Send + Sync>,
    /// The MCP servers' state: each one's "On my local network" flag, and where a refused
    /// renewal sets `NeedsSignIn`.
    mcp: Arc<McpState>,
    /// One lock per secret name, created on first use.
    locks: Mutex<HashMap<String, Arc<tokio::sync::Mutex<Backoff>>>>,
    /// Refreshes spawned and not yet ended ([`Refresher::settle`]).
    in_flight: Arc<tokio::sync::watch::Sender<usize>>,
}

/// Counts one spawned refresh in [`Refresher::in_flight`] until it is dropped (the refresh
/// ended, or its runtime dropped it).
struct InFlight(Arc<tokio::sync::watch::Sender<usize>>);

impl InFlight {
    fn new(count: &Arc<tokio::sync::watch::Sender<usize>>) -> Self {
        count.send_modify(|n| *n += 1);
        Self(count.clone())
    }
}

impl Drop for InFlight {
    fn drop(&mut self) {
        self.0.send_modify(|n| *n -= 1);
    }
}

impl Refresher {
    /// A refresher over `store` that posts through `http`, audits to `policy` (the agent's,
    /// F2), reads the time from `clock`, runs each refresh on `core` (the core runtime, F3) and
    /// calls `on_change` after each write (the agent reloads egress and its providers). An MCP
    /// sign-in refused for good sets its server's state in `mcp`.
    pub fn new(
        store: Arc<SecretStore>,
        http: Arc<AuthHttp>,
        policy: Arc<PolicyStore>,
        clock: Arc<dyn Clock>,
        core: tokio::runtime::Handle,
        on_change: Arc<dyn Fn() + Send + Sync>,
        mcp: Arc<McpState>,
    ) -> Arc<Self> {
        Arc::new_cyclic(|me| Self {
            me: me.clone(),
            store,
            http,
            policy,
            clock,
            core,
            on_change,
            mcp,
            locks: Mutex::new(HashMap::new()),
            in_flight: Arc::new(tokio::sync::watch::Sender::new(0)),
        })
    }

    /// Waits until no spawned refresh is running, at most `bound`; whether none is. A refresh
    /// holds the store, and through it the data directory's lock, so [`crate::agent::Agent::close`]
    /// waits here: the refresh still completes and stores (F3), and the directory is free when
    /// the close returns. Call once no request can start a refresh any more (egress is shut).
    pub async fn settle(&self, bound: std::time::Duration) -> bool {
        let mut rx = self.in_flight.subscribe();
        tokio::time::timeout(bound, rx.wait_for(|n| *n == 0))
            .await
            .is_ok_and(|r| r.is_ok())
    }

    fn now_ms(&self) -> u64 {
        self.clock.now_ms()
    }

    /// The stored sign-in under `binding` while it is still the one egress applies: an `oauth`
    /// credential, with an access and a refresh token, sealed with the same binding. Anything
    /// else (signed out, expired, no refresh token, replaced by a key or another method) is
    /// `SignInExpired`: a built-in provider's sign-in without a refresh token cannot be renewed.
    fn usable(&self, binding: &SecretBinding, name: &str) -> Result<OAuthCredential, EgressError> {
        match self.store.credential(&binding.name) {
            Ok(Some((stored, Credential::Oauth(c))))
                if stored == *binding && !c.refresh.is_empty() && !c.access.is_empty() =>
            {
                Ok(c)
            }
            Ok(_) => Err(EgressError::sign_in_expired(name)),
            Err(e) => Err(EgressError::Storage(format!(
                "reading the {name} sign-in: {e}"
            ))),
        }
    }

    /// Whether `c`'s access token has more than the margin left.
    fn fresh(&self, c: &OAuthCredential) -> bool {
        let now = i64::try_from(self.now_ms()).unwrap_or(i64::MAX);
        c.expires_ms.saturating_sub(now) > REFRESH_MARGIN_MS
    }

    fn lock_for(&self, name: &str) -> Arc<tokio::sync::Mutex<Backoff>> {
        self.locks
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entry(name.to_owned())
            .or_default()
            .clone()
    }

    fn audit(&self, provider: &str, outcome: String) {
        self.policy.record(AuditEvent {
            ext: None,
            kind: AuditKind::SignInRefresh {
                provider: provider.to_owned(),
                outcome,
            },
        });
    }

    /// Under the provider's lock (`guard`), on the core runtime: reads the entry again, then
    /// renews it unless it is fresh or the provider is backing off, and stores the result.
    async fn renew(
        self: Arc<Self>,
        binding: SecretBinding,
        row: &'static BuiltinProvider,
        m: &'static OAuthMethod,
        mut guard: OwnedMutexGuard<Backoff>,
    ) -> Result<Zeroizing<String>, EgressError> {
        let name = row.name;
        let old = self.usable(&binding, name)?;
        if self.fresh(&old) {
            return Ok(old.access);
        }
        if self.now_ms() < guard.until_ms {
            return Err(EgressError::sign_in_refresh_failed(name, &guard.reason));
        }
        let issued = old
            .meta
            .as_ref()
            .and_then(|meta| meta.get(CLIENT_ID))
            .map(String::as_str)
            .or(m.client_id)
            .unwrap_or_default()
            .to_owned();
        log::info!(target: LOG, "renewing the {} sign-in", row.id);
        let answer = refresh_tokens(&self.http, m, &issued, &old.refresh).await;
        // Only while the stored entry still holds the refresh token renewed here (F1).
        let same = |cur: Option<&Credential>| matches!(cur, Some(Credential::Oauth(c)) if c.refresh == old.refresh);
        match answer {
            Ok(a) => {
                guard.until_ms = 0;
                let now = i64::try_from(self.now_ms()).unwrap_or(i64::MAX);
                let new = OAuthCredential {
                    method: old.method.clone(),
                    access: a.access,
                    refresh: a.refresh.unwrap_or_else(|| old.refresh.clone()),
                    expires_ms: now.saturating_add(a.expires_in.saturating_mul(1000)),
                    account: old.account.clone(),
                    scopes: Some(a.scopes),
                    meta: old.meta.clone(),
                };
                let access = new.access.clone();
                match self
                    .store
                    .replace_if(binding.clone(), Credential::Oauth(new), same)
                {
                    Ok(true) => {
                        self.audit(row.id, "ok".into());
                        (self.on_change)();
                        Ok(access)
                    }
                    // Signed out, or signed in again, meanwhile: what is stored now stands.
                    Ok(false) => self.usable(&binding, name).map(|c| c.access),
                    Err(e) => {
                        log::error!(target: LOG, "storing the renewed {} sign-in: {e}", row.id);
                        Err(EgressError::Storage(format!(
                            "storing the renewed {name} sign-in: {e}"
                        )))
                    }
                }
            }
            Err(e) if e.is_invalid_grant() => {
                let reason = e.reason(name);
                log::warn!(target: LOG, "the {} sign-in expired: {reason}", row.id);
                let expired = OAuthCredential::expired_shape(&old.method, old.meta.clone());
                match self
                    .store
                    .replace_if(binding.clone(), Credential::Oauth(expired), same)
                {
                    Ok(true) => {
                        self.audit(row.id, format!("failed: {reason}"));
                        (self.on_change)();
                        Err(EgressError::sign_in_expired(name))
                    }
                    Ok(false) => self.usable(&binding, name).map(|c| c.access),
                    Err(err) => {
                        log::error!(target: LOG, "storing the expired {} sign-in: {err}", row.id);
                        Err(EgressError::sign_in_expired(name))
                    }
                }
            }
            Err(e) => {
                let reason = e.reason(name);
                log::warn!(target: LOG, "renewing the {} sign-in failed: {reason}", row.id);
                guard.until_ms = self
                    .now_ms()
                    .saturating_add(u64::try_from(REFRESH_BACKOFF.as_millis()).unwrap_or(u64::MAX));
                guard.reason = reason.clone();
                self.audit(row.id, format!("failed: {reason}"));
                Err(EgressError::sign_in_refresh_failed(name, &reason))
            }
        }
    }

    // ---- MCP sign-ins (Phase 5 Task 10) ----

    /// The stored MCP sign-in under `binding` while it is still the one egress applies: an
    /// `mcp_oauth` credential with an access token, sealed with the same binding. Its refresh
    /// token may be empty (D16). Anything else is `McpSignInNeeded`.
    fn mcp_usable(
        &self,
        binding: &SecretBinding,
        server: &str,
    ) -> Result<OAuthCredential, EgressError> {
        match self.store.credential(&binding.name) {
            Ok(Some((stored, Credential::Oauth(c))))
                if stored == *binding && c.method == MCP_OAUTH_METHOD && !c.access.is_empty() =>
            {
                Ok(c)
            }
            Ok(_) => Err(EgressError::mcp_sign_in_needed(server)),
            Err(e) => Err(EgressError::Storage(format!(
                "reading the {server} sign-in: {e}"
            ))),
        }
    }

    /// Whether egress sends `c`'s access token as it is: it has no refresh token (D16), no known
    /// expiry (a 401 renews it), or more than [`MCP_REFRESH_MARGIN_MS`] left.
    fn mcp_as_is(&self, c: &OAuthCredential) -> bool {
        let now = i64::try_from(self.now_ms()).unwrap_or(i64::MAX);
        c.refresh.is_empty()
            || c.expires_ms == i64::MAX
            || c.expires_ms.saturating_sub(now) > MCP_REFRESH_MARGIN_MS
    }

    fn audit_mcp(&self, server: &str, outcome: String, issuer_host: &str) {
        self.policy.record(AuditEvent {
            ext: None,
            kind: AuditKind::McpSignInRefresh {
                server: server.to_owned(),
                outcome,
                issuer_host: issuer_host.to_owned(),
            },
        });
    }

    /// Under `binding`'s lock (`guard`), on the core runtime: reads the sign-in again, then
    /// renews it unless it is sent as it is now or the server is backing off.
    async fn renew_mcp(
        self: Arc<Self>,
        binding: SecretBinding,
        server: String,
        mut guard: OwnedMutexGuard<Backoff>,
    ) -> Result<Zeroizing<String>, EgressError> {
        let old = self.mcp_usable(&binding, &server)?;
        if self.mcp_as_is(&old) {
            return Ok(old.access);
        }
        if self.now_ms() < guard.until_ms {
            return Err(EgressError::mcp_sign_in_refresh_failed(
                &server,
                &guard.reason,
            ));
        }
        match self.send_mcp(&binding, &server, &old, &mut guard).await {
            McpSent::Renewed(access) => Ok(access),
            McpSent::Replaced => self.mcp_usable(&binding, &server).map(|c| c.access),
            McpSent::Refused => Err(EgressError::mcp_sign_in_needed(&server)),
            McpSent::Failed(e) => Err(e),
        }
    }

    /// [`Self::force_mcp`]'s work, under the lock (`guard`), on the core runtime.
    async fn force_mcp_locked(
        self: Arc<Self>,
        server: String,
        stale_hash: [u8; 32],
        mut guard: OwnedMutexGuard<Backoff>,
    ) -> Result<ForceOutcome, EgressError> {
        let name = crate::mcp::secret_name(&server);
        let (binding, old) = match self.store.credential(&name) {
            Ok(Some((b, Credential::Oauth(c))))
                if c.method == MCP_OAUTH_METHOD && !c.access.is_empty() =>
            {
                (b, c)
            }
            Ok(_) => return Ok(ForceOutcome::NoRefresh),
            Err(e) => {
                return Err(EgressError::Storage(format!(
                    "reading the {server} sign-in: {e}"
                )))
            }
        };
        // Hashed in place, as egress hashed the token it sent (Task 9).
        let stored: [u8; 32] = sha2::Sha256::digest(old.access.as_bytes()).into();
        if stored != stale_hash {
            return Ok(ForceOutcome::AlreadyNewer);
        }
        if old.refresh.is_empty() {
            return Ok(ForceOutcome::NoRefresh);
        }
        if self.mcp.forced(&server) == Some(stored) {
            return Ok(ForceOutcome::Repeated);
        }
        if self.now_ms() < guard.until_ms {
            return Err(EgressError::mcp_sign_in_refresh_failed(
                &server,
                &guard.reason,
            ));
        }
        match self.send_mcp(&binding, &server, &old, &mut guard).await {
            McpSent::Renewed(access) => {
                // Under the lock: a 401 on this new token is not renewed again.
                self.mcp
                    .set_forced(&server, sha2::Sha256::digest(access.as_bytes()).into());
                Ok(ForceOutcome::Renewed)
            }
            McpSent::Replaced => Ok(ForceOutcome::AlreadyNewer),
            McpSent::Refused => Ok(ForceOutcome::Refused),
            McpSent::Failed(e) => Err(e),
        }
    }

    /// Sends `old`'s refresh grant to the token endpoint in its `meta`, and stores the outcome
    /// under `replace_if` (2h F1): only while `binding.name` still holds `old`'s tokens.
    async fn send_mcp(
        &self,
        binding: &SecretBinding,
        server: &str,
        old: &OAuthCredential,
        guard: &mut Backoff,
    ) -> McpSent {
        let meta = old.meta.as_ref().and_then(McpMeta::from_map);
        let endpoint = meta
            .as_ref()
            .and_then(|m| url::Url::parse(&m.token_endpoint).ok());
        let (Some(meta), Some(endpoint)) = (meta, endpoint) else {
            // A sign-in stored without its details cannot be renewed; only a new one helps.
            log::error!(target: LOG, "the {server} sign-in has no token endpoint to renew at");
            return McpSent::Failed(EgressError::mcp_sign_in_needed(server));
        };
        // A refusal for good marks the server only under this generation (final review M1).
        let generation = self.mcp.generation(server);
        let issuer_host = url::Url::parse(&meta.issuer)
            .ok()
            .and_then(|u| u.host_str().map(str::to_owned))
            .unwrap_or_default();
        // A new client for this one refresh, allowing only the token endpoint's origin, its
        // budget starting now (preflight F30).
        let server_url = url::Url::parse(&meta.server_url).ok();
        let local_network = server_url
            .as_ref()
            .and_then(|u| self.mcp.endpoint_for(u))
            .is_some_and(|e| e.server == server && e.local_network);
        let mut http = self.http.discovered(AuthScope {
            server_origin: server_url
                .map(|u| u.origin().ascii_serialization())
                .unwrap_or_default(),
            local_network,
        });
        http.allow(&endpoint);
        let form = refresh_form(&old.refresh, &meta.client_id, &meta.resource);
        log::info!(target: LOG, "renewing the {server} sign-in");
        let answer = match http.post(endpoint.as_str(), AuthBody::Form(form)).await {
            Ok(a) => parse_token_answer(a.status, &a.body).map_err(|f| match f {
                TokenFail::OAuth(code) => SignInFail::Answered {
                    host: endpoint.host_str().unwrap_or_default().to_owned(),
                    code,
                },
                TokenFail::Http(status) => SignInFail::Http(status),
                TokenFail::NotUnderstood => SignInFail::NotUnderstood,
            }),
            Err(e) => Err(SignInFail::from(e)),
        };
        // Only while the stored entry still holds the tokens renewed here (F1).
        let same = |cur: Option<&Credential>| {
            matches!(cur, Some(Credential::Oauth(c))
                if c.refresh == old.refresh && c.access == old.access)
        };
        let fail = match answer {
            Ok(t) => {
                guard.until_ms = 0;
                let now = i64::try_from(self.now_ms()).unwrap_or(i64::MAX);
                // As the exchange stores it: without `expires_in` only a 401 renews it; `as`
                // saturates a huge value.
                let expires_ms = match t.expires_in {
                    Some(secs) => now.saturating_add((secs * 1000.0).ceil() as i64),
                    None => i64::MAX,
                };
                let new = OAuthCredential {
                    method: old.method.clone(),
                    access: t.access,
                    // A missing `refresh_token` keeps the old one, a missing `scope` the granted
                    // one (`PMO/flow.js` L154, L270–L271).
                    refresh: t.refresh.unwrap_or_else(|| old.refresh.clone()),
                    expires_ms,
                    account: old.account.clone(),
                    scopes: match t.scope {
                        Some(s) => Some(s.split_whitespace().map(str::to_owned).collect()),
                        None => old.scopes.clone(),
                    },
                    meta: old.meta.clone(),
                };
                let access = new.access.clone();
                return match self
                    .store
                    .replace_if(binding.clone(), Credential::Oauth(new), same)
                {
                    Ok(true) => {
                        self.audit_mcp(server, "ok".into(), &issuer_host);
                        (self.on_change)();
                        McpSent::Renewed(access)
                    }
                    Ok(false) => McpSent::Replaced,
                    Err(e) => {
                        log::error!(target: LOG, "storing the renewed {server} sign-in: {e}");
                        McpSent::Failed(EgressError::Storage(format!(
                            "storing the renewed {server} sign-in: {e}"
                        )))
                    }
                };
            }
            Err(fail) => fail,
        };
        let reason = fail.reason(server);
        // `Some(client gone)` when the authorization server refused the renewal for good.
        let for_good = match &fail {
            SignInFail::Answered { code, .. } => match code.as_str() {
                "invalid_grant" => Some(false),
                "invalid_client" | "unauthorized_client" => Some(true),
                _ => None,
            },
            _ => None,
        };
        let Some(client_gone) = for_good else {
            log::warn!(target: LOG, "renewing the {server} sign-in failed: {reason}");
            guard.until_ms = self
                .now_ms()
                .saturating_add(u64::try_from(REFRESH_BACKOFF.as_millis()).unwrap_or(u64::MAX));
            guard.reason = reason.clone();
            self.audit_mcp(server, format!("failed: {reason}"), &issuer_host);
            return McpSent::Failed(EgressError::mcp_sign_in_refresh_failed(server, &reason));
        };
        log::warn!(target: LOG, "the {server} sign-in expired: {reason}");
        let mut kept = old.meta.clone();
        // The client itself is gone (P5): a DCR client is not reused by the next sign-in.
        if client_gone && meta.registration == Registration::Dcr {
            if let Some(m) = kept.as_mut() {
                for k in DCR_CLIENT_KEYS {
                    m.remove(k);
                }
            }
        }
        let expired = OAuthCredential::expired_shape(&old.method, kept);
        match self
            .store
            .replace_if(binding.clone(), Credential::Oauth(expired), same)
        {
            Ok(true) => {
                self.audit_mcp(server, format!("failed: {reason}"), &issuer_host);
                // Not serialized with `store_mcp_sign_in`: a sign-in stored since `send` began
                // (a new generation) keeps its state.
                self.mcp.bump_auth_at(
                    server,
                    generation,
                    Some(McpAuthState::NeedsSignIn(McpNeed::SignInAgain)),
                );
                (self.on_change)();
                McpSent::Refused
            }
            Ok(false) => McpSent::Replaced,
            Err(e) => {
                log::error!(target: LOG, "storing the expired {server} sign-in: {e}");
                McpSent::Failed(EgressError::mcp_sign_in_needed(server))
            }
        }
    }

    /// [`TokenSource::access`] for server `server`'s MCP sign-in under `binding`.
    async fn mcp_access(
        &self,
        binding: &SecretBinding,
        server: String,
    ) -> Result<Zeroizing<String>, EgressError> {
        let c = self.mcp_usable(binding, &server)?;
        if self.mcp_as_is(&c) {
            return Ok(c.access);
        }
        drop(c);
        let me = self
            .me
            .upgrade()
            .ok_or_else(|| EgressError::mcp_sign_in_needed(&server))?;
        let guard = self.lock_for(&binding.name).lock_owned().await;
        // Spawned, as a provider's is (F3).
        let counted = InFlight::new(&self.in_flight);
        let renew = me.renew_mcp(binding.clone(), server, guard);
        let task = self.core.spawn(async move {
            let _counted = counted;
            renew.await
        });
        task.await.unwrap_or_else(|e| {
            Err(EgressError::Network(format!(
                "the sign-in renewal stopped: {e}"
            )))
        })
    }

    /// Renews server `server`'s MCP sign-in once, ignoring the margin, under its lock, only
    /// while the stored access token's SHA-256 is `stale_hash` (the token a 401 refused, Task
    /// 11). A refresh once sent completes and stores, as [`TokenSource::access`]'s does.
    pub(crate) fn force_mcp(
        &self,
        server: &str,
        stale_hash: [u8; 32],
    ) -> BoxFuture<'_, Result<ForceOutcome, EgressError>> {
        let server = server.to_owned();
        async move {
            let me = self
                .me
                .upgrade()
                .ok_or_else(|| EgressError::mcp_sign_in_needed(&server))?;
            let guard = self
                .lock_for(&crate::mcp::secret_name(&server))
                .lock_owned()
                .await;
            let counted = InFlight::new(&self.in_flight);
            let force = me.force_mcp_locked(server, stale_hash, guard);
            let task = self.core.spawn(async move {
                let _counted = counted;
                force.await
            });
            task.await.unwrap_or_else(|e| {
                Err(EgressError::Network(format!(
                    "the sign-in renewal stopped: {e}"
                )))
            })
        }
        .boxed()
    }
}

impl TokenSource for Refresher {
    fn access<'a>(
        &'a self,
        binding: &'a SecretBinding,
    ) -> BoxFuture<'a, Result<Zeroizing<String>, EgressError>> {
        async move {
            let (row, m) = match crate::egress::token_kind(binding) {
                Some(TokenKind::Provider(row, m)) => (row, m),
                Some(TokenKind::Mcp { server }) => return self.mcp_access(binding, server).await,
                None => return Err(EgressError::sign_in_expired(&binding.name)),
            };
            let c = self.usable(binding, row.name)?;
            if self.fresh(&c) {
                return Ok(c.access);
            }
            drop(c);
            let me = self
                .me
                .upgrade()
                .ok_or_else(|| EgressError::sign_in_expired(row.name))?;
            let guard = self.lock_for(&binding.name).lock_owned().await;
            // Spawned, not awaited in place: dropping this request does not cancel the refresh,
            // and the task outlives the agent's egress runtime (F3).
            let counted = InFlight::new(&self.in_flight);
            let renew = me.renew(binding.clone(), row, m, guard);
            let task = self.core.spawn(async move {
                let _counted = counted;
                renew.await
            });
            task.await.unwrap_or_else(|e| {
                Err(EgressError::Network(format!(
                    "the sign-in renewal stopped: {e}"
                )))
            })
        }
        .boxed()
    }
}
