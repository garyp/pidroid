//! Settings → Providers sign-in (plan 2h Task 6, Decision 14; spec "Sign-in session", C13, C14,
//! C17): the `App` calls that start, watch, finish and cancel a sign-in
//! ([`crate::signin::session`]), and its store.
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
use crate::policy::{AuditEvent, AuditKind, AuditSink as _, PolicyStore};
use crate::providers::builtin::{AuthMethod, BuiltinProvider, OAuthMethod, RedirectPort};
use crate::providers::custom::CustomStore;
use crate::providers::{builtin, method_binding};
use crate::secrets::Credential;
use crate::signin::install_id;
use crate::signin::session::{Params, SignInSession, SignInStart, SignInState, Stop};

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
            provider: b,
            method: m,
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
    pub(crate) async fn end_sign_in(&self) {
        let session = self
            .sign_in
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        if let Some(session) = session {
            session.end(Stop::Cancelled).await;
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
