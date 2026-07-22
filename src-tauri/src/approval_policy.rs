use base64::Engine;
use parking_lot::Mutex;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;
use tauri::State;

/// A dangerous action that requires approval.
#[derive(Clone, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
pub struct ApprovalScope {
    /// e.g. "write_extensions", "write_approvals", "write_settings", "write_stronghold",
    /// "fs_write", "fs_remove".
    pub action: String,
    /// Path or other target identifier. Use "*" for "any target of this action".
    pub target: String,
}

/// Lifetime of a granted approval.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalLifetime {
    /// Consumed by the first matching action and then dropped.
    Once,
    /// Lives for the rest of the current process.
    Session,
    /// Treated as Session in Phase 3a; real per-project persistence arrives in Phase 4.
    Project,
}

#[derive(Default)]
struct Inner {
    /// Tokens that have been issued via `request_approval` but not yet granted.
    pending: HashMap<String, ApprovalScope>,
    /// Scopes the user has granted for the lifetime of this process.
    granted_session: Vec<ApprovalScope>,
    /// One-shot grants (consumed on first match).
    granted_once: Vec<ApprovalScope>,
}

#[derive(Clone, Default)]
pub struct ApprovalStore(Arc<Mutex<Inner>>);

impl ApprovalStore {
    pub fn new() -> Self {
        Self::default()
    }

    /// Mint a fresh opaque token, remember which scope it's tied to.
    pub fn request(&self, scope: ApprovalScope) -> String {
        let mut bytes = [0u8; 16];
        rand::thread_rng().fill_bytes(&mut bytes);
        let token = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes);
        self.0.lock().pending.insert(token.clone(), scope);
        token
    }

    /// Returns Ok if `scope` is already covered by a granted approval (and consumes
    /// any matching `Once` grant). Returns Err with a freshly-minted token otherwise.
    pub fn check(&self, scope: &ApprovalScope) -> Result<(), String> {
        let mut inner = self.0.lock();
        // Session grants — never consumed.
        if inner.granted_session.iter().any(|g| matches(g, scope)) {
            return Ok(());
        }
        // Once grants — consume on match.
        if let Some(idx) = inner.granted_once.iter().position(|g| matches(g, scope)) {
            inner.granted_once.remove(idx);
            return Ok(());
        }
        let token = {
            let mut bytes = [0u8; 16];
            rand::thread_rng().fill_bytes(&mut bytes);
            base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
        };
        inner.pending.insert(token.clone(), scope.clone());
        Err(format!(
            "NeedsApproval:{token}:{action}:{target}",
            token = token,
            action = scope.action,
            target = scope.target
        ))
    }

    pub fn grant(&self, token: &str, lifetime: ApprovalLifetime) -> Result<(), String> {
        let mut inner = self.0.lock();
        let scope = inner
            .pending
            .remove(token)
            .ok_or_else(|| format!("unknown approval token: {token}"))?;
        match lifetime {
            ApprovalLifetime::Once => inner.granted_once.push(scope),
            // Project == Session in Phase 3a (no per-project persistence yet).
            ApprovalLifetime::Session | ApprovalLifetime::Project => {
                inner.granted_session.push(scope);
            }
        }
        Ok(())
    }

    pub fn revoke(&self, scope: &ApprovalScope) {
        let mut inner = self.0.lock();
        inner.granted_session.retain(|g| !matches(g, scope));
        inner.granted_once.retain(|g| !matches(g, scope));
    }

    /// Pre-grant a session-level approval without minting a token first.
    ///
    /// Equivalent to `request(scope)` + `grant(token, ApprovalLifetime::Session)`,
    /// but without the token round-trip. The grant lives for the rest of the
    /// process, composes with prefix matching (a grant for "exports" covers
    /// "exports/foo.jsonl"), and can be cleared via `revoke`.
    ///
    /// Used at startup to auto-approve known-safe operations (e.g. user-initiated
    /// exports) so they don't trigger an approval dialog.
    pub fn auto_grant(&self, action: &str, target: &str) {
        let mut inner = self.0.lock();
        inner.granted_session.push(ApprovalScope {
            action: action.into(),
            target: target.into(),
        });
    }
}

fn matches(grant: &ApprovalScope, requested: &ApprovalScope) -> bool {
    if grant.action != requested.action {
        return false;
    }
    if grant.target == "*" {
        return true;
    }
    // Allow path-prefix matches (e.g. a grant for "extensions/" covers "extensions/foo.ts").
    requested.target == grant.target
        || requested.target.starts_with(&format!("{}/", grant.target))
}

// -----------------------------------------------------------------------------
// Tauri commands
// -----------------------------------------------------------------------------

#[tauri::command]
pub fn approval_request(
    store: State<ApprovalStore>,
    action: String,
    target: String,
) -> String {
    store.request(ApprovalScope { action, target })
}

#[tauri::command]
pub fn approval_grant(
    store: State<ApprovalStore>,
    token: String,
    lifetime: ApprovalLifetime,
) -> Result<(), String> {
    store.grant(&token, lifetime)
}

#[tauri::command]
pub fn approval_revoke(
    store: State<ApprovalStore>,
    action: String,
    target: String,
) -> () {
    store.revoke(&ApprovalScope { action, target });
}

#[tauri::command]
pub fn approval_enforce(
    store: State<ApprovalStore>,
    action: String,
    target: String,
) -> Result<(), String> {
    store.check(&ApprovalScope { action, target })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(action: &str, target: &str) -> ApprovalScope {
        ApprovalScope { action: action.into(), target: target.into() }
    }

    #[test]
    fn check_returns_needs_approval_for_unseen_scope() {
        let store = ApprovalStore::new();
        let err = store.check(&s("write_extensions", "extensions/foo.ts")).unwrap_err();
        assert!(err.starts_with("NeedsApproval:"));
        let token = err.split(':').nth(1).unwrap();
        assert!(store.0.lock().pending.contains_key(token));
    }

    #[test]
    fn grant_once_is_consumed_on_first_match() {
        let store = ApprovalStore::new();
        let err = store.check(&s("write_extensions", "extensions/foo.ts")).unwrap_err();
        let token = err.split(':').nth(1).unwrap().to_string();
        store.grant(&token, ApprovalLifetime::Once).unwrap();
        assert!(store.check(&s("write_extensions", "extensions/foo.ts")).is_ok());
        assert!(store.check(&s("write_extensions", "extensions/foo.ts")).is_err());
    }

    #[test]
    fn grant_session_persists() {
        let store = ApprovalStore::new();
        let err = store.check(&s("write_settings", "settings.json")).unwrap_err();
        let token = err.split(':').nth(1).unwrap().to_string();
        store.grant(&token, ApprovalLifetime::Session).unwrap();
        for _ in 0..5 {
            assert!(store.check(&s("write_settings", "settings.json")).is_ok());
        }
    }

    #[test]
    fn revoke_clears_session_grants() {
        let store = ApprovalStore::new();
        let err = store.check(&s("write_settings", "settings.json")).unwrap_err();
        let token = err.split(':').nth(1).unwrap().to_string();
        store.grant(&token, ApprovalLifetime::Session).unwrap();
        store.revoke(&s("write_settings", "settings.json"));
        assert!(store.check(&s("write_settings", "settings.json")).is_err());
    }

    #[test]
    fn star_target_covers_any_target() {
        let store = ApprovalStore::new();
        let err = store.check(&s("write_extensions", "*")).unwrap_err();
        let token = err.split(':').nth(1).unwrap().to_string();
        store.grant(&token, ApprovalLifetime::Session).unwrap();
        assert!(store.check(&s("write_extensions", "extensions/foo.ts")).is_ok());
        assert!(store.check(&s("write_extensions", "extensions/bar.ts")).is_ok());
    }

    #[test]
    fn prefix_grant_covers_descendant() {
        let store = ApprovalStore::new();
        let err = store.check(&s("fs_write", "extensions")).unwrap_err();
        let token = err.split(':').nth(1).unwrap().to_string();
        store.grant(&token, ApprovalLifetime::Session).unwrap();
        assert!(store.check(&s("fs_write", "extensions/foo.ts")).is_ok());
        assert!(store.check(&s("fs_write", "extensions/sub/dir/x")).is_ok());
        assert!(store.check(&s("fs_write", "settings.json")).is_err());
    }

    #[test]
    fn unknown_token_grant_errors() {
        let store = ApprovalStore::new();
        let err = store.grant("not-a-real-token", ApprovalLifetime::Once).unwrap_err();
        assert!(err.contains("unknown approval token"));
    }

    #[test]
    fn enforce_returns_needs_approval_then_ok_after_grant() {
        let store = ApprovalStore::new();
        let scope = ApprovalScope { action: "write_extensions".into(), target: "/home/user/.pi/resources/extensions/memory.js".into() };
        let err = store.check(&scope).unwrap_err();
        assert!(err.starts_with("NeedsApproval:"), "got {err}");
        let token = err.split(':').nth(1).unwrap().to_string();
        store.grant(&token, ApprovalLifetime::Session).unwrap();
        assert!(store.check(&scope).is_ok());
    }
}
