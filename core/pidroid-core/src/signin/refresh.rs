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

use std::collections::HashMap;
use std::sync::{Arc, Mutex, Weak};

use futures::future::BoxFuture;
use futures::FutureExt as _;
use tokio::sync::OwnedMutexGuard;
use zeroize::Zeroizing;

use super::exchange::refresh_tokens;
use crate::broker::Clock;
use crate::egress::auth_http::AuthHttp;
use crate::egress::{EgressError, SecretBinding, TokenSource};
use crate::policy::{AuditEvent, AuditKind, AuditSink as _, PolicyStore};
use crate::providers::builtin::{BuiltinProvider, OAuthMethod};
use crate::providers::oauth::{REFRESH_BACKOFF, REFRESH_MARGIN_MS};
use crate::secrets::{Credential, OAuthCredential, SecretStore};

const LOG: &str = "pidroid::signin";
/// The `meta` key of the client id the provider issued at sign-in.
const CLIENT_ID: &str = "clientId";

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
    /// calls `on_change` after each write (the agent reloads egress and its providers).
    pub fn new(
        store: Arc<SecretStore>,
        http: Arc<AuthHttp>,
        policy: Arc<PolicyStore>,
        clock: Arc<dyn Clock>,
        core: tokio::runtime::Handle,
        on_change: Arc<dyn Fn() + Send + Sync>,
    ) -> Arc<Self> {
        Arc::new_cyclic(|me| Self {
            me: me.clone(),
            store,
            http,
            policy,
            clock,
            core,
            on_change,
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
}

impl TokenSource for Refresher {
    fn access<'a>(
        &'a self,
        binding: &'a SecretBinding,
    ) -> BoxFuture<'a, Result<Zeroizing<String>, EgressError>> {
        async move {
            let Some((row, m)) = crate::egress::tokens_method(binding) else {
                return Err(EgressError::sign_in_expired(&binding.name));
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
