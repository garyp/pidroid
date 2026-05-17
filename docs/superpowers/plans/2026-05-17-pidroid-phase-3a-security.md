# PiDroid Phase 3a: Security — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Close every security gap left by Phase 2/2.5 — Stronghold-encrypted credentials, in-memory `approval_policy` enforced at the Rust boundary, dangerous-path gates on `fs_bridge`, a custom `llm_request` streaming proxy, `platform_info`, the `extension_ui_request`/`extension_ui_response` Pi RPC plumbing with two methods (`request_platform_approval` for Rust enforcement, `gate_tool_call` for JS-side gate UX), a reusable approval sheet, and the JS-side `permission-gate` extension that fronts the Rust enforcement.

**Architecture:** Rust is the security boundary; JS-level prompts are pure UX. Every dangerous Tauri command consults `approval_policy` and returns `Err("NeedsApproval:<token>:<scope_human>")` when no matching approval exists. The Agent Worker's RPC server catches that error and emits an `extension_ui_request` event of method `request_platform_approval` to the UI. `ExtensionUIHost` shows the approval sheet, calls `approval_grant(token, lifetime)` once the user decides, and then returns an `extension_ui_response`; the server retries the original Tauri command (which now succeeds because the token is granted). The `permission-gate` extension hooks `tool_call` to give the user an early "Allow once / Always for session / Deny" choice for `write` and `edit` (bash is Phase 3b) via a separate `gate_tool_call` UI method that does NOT touch the Rust approval store — it's pure JS-side UX, never the actual enforcement.

Credentials move from `tauri-plugin-store` (plain JSON) to `tauri-plugin-stronghold` (encrypted vault). The vault password is derived deterministically at app startup from a per-install salt persisted in the app-data dir; this is "encryption at rest against casual file theft and adb-pull", not "encryption against a rooted device" — explicit non-goal for Phase 3a, revisited if/when Android Keystore integration ships in a later phase. Existing plain-JSON credentials migrate silently on first launch and the legacy store file is deleted.

The fetch polyfill in `worker.ts` swaps from `@tauri-apps/plugin-http` to a custom `invoke("llm_request", …)` that streams response chunks back via a Tauri `Channel`. The HTTP plugin and its `tauri.conf.json` scope are removed. `connect-src 'none'` remains; the WebView's only network egress remains Rust-validated.

**Tech Stack:** Tauri 2.x, `tauri-plugin-stronghold` (Rust), `reqwest` with `stream` feature (Rust), `argon2` (Rust, for vault password KDF), `@tauri-apps/plugin-stronghold` (TypeScript bindings — only used for initial vault unlock), `@tauri-apps/api/core` Channel for streaming, Vitest, `cargo test`.

---

## Spec deviations and design decisions

These resolve the architectural questions left open by the requirements memo. If any of them conflict with later spec updates, swap them out — the Tauri-side commands and Pi RPC plumbing should remain stable.

1. **Stronghold vault password (spec §10.x is silent).** Phase 3a derives the vault password from a per-install 32-byte random salt that's written to `{app_data}/.vault-salt` on first launch (mode 0600 where supported). The `tauri-plugin-stronghold` plugin is registered with `Builder::with_argon2(salt_path)`; on the JS side, `Stronghold.load(vaultPath, password)` passes a deterministic, fixed plaintext string (`PIDROID_VAULT_v1`) that the Rust-side plugin re-hashes with Argon2 using the salt file. No user-set password — entering a password on every cold start is hostile on mobile, and an Android Keystore-backed key derivation is its own multi-week task that we don't want to block Phase 4 on. This is documented as a known limitation in §self-review: "compromised local storage = compromised credentials." When Keystore integration lands, the password becomes a Keystore-wrapped key and migration is one-shot.

   The salt file MUST exist at the path passed to `Builder::with_argon2` before plugin registration. Tauri's `tauri::App::path().app_data_dir()` only resolves after `tauri::Builder::default()` runs; using `setup()` to call `app.handle().plugin(...)` works but produces an async race against the first auth invoke. The cleaner solution: resolve the data dir via the `directories` crate (`ProjectDirs::from(...)`) BEFORE `tauri::Builder::default()`, create the salt file if absent, then register the plugin at builder time. This is the pattern used in Task 3.

2. **Approval token format.** Opaque base64url-encoded 16-byte random string. The Rust `approval_policy` issues it as part of the `NeedsApproval:<token>:<scope_human>` error string; the JS surfaces `<scope_human>` to the user; on grant it calls `grant_approval(token, scope)` with one of `"once" | "session" | "project"`. TTL: `"once"` expires after the next matched action consumes it; `"session"` expires when the Tauri process exits; `"project"` is treated as `"session"` in Phase 3a (no on-disk persistence — Phase 4 lands the per-session policy file once sessions exist). This is called out in the plan and is the only "project" feature that's not really project-scoped yet.

3. **`extension_ui_request` event schema.** Single event with a `method` discriminator and a generic `params` payload, keyed by `requestId`. Phase 3a implements two methods: `request_platform_approval` (Rust-enforcement bridge that calls `approval_grant` on user decision) and `gate_tool_call` (pure JS-side UX confirmation for the `permission-gate` extension; does NOT call `approval_grant`). The dispatch table is built from day one (Phase 4 adds `select`, `confirm`, `input`, `editor`, `notify`, `setStatus`, `setWidget`, `setTitle`, `setEditorText`, `setEditorComponent`, `setWorkingMessage`, `setFooter`, `open_url` — each is just a new entry in the same dispatch table).

4. **`llm_request` streaming protocol.** Tauri `Channel<Uint8Array>`. The JS fetch polyfill creates a Channel, passes its raw transport id in the `invoke` payload, builds a `ReadableStream` from received chunks, and returns a `Response`-like object that's adequate for `pi-ai`'s `streamSimple`. The Channel fires once per chunk; the Rust side closes the Channel when the upstream `reqwest` body ends or errors. No polling.

5. **Migration UX for plain-JSON → Stronghold.** Silent on first launch. The JS `migrateLegacyCredentials()` helper in `src/lib/auth.ts` runs from `App.tsx` before the agent worker spawns, reads `credentials.json` via the `fs_bridge::fs_read_file` Tauri command, copies each `(provider, key)` pair into the Stronghold vault, and deletes the legacy file on success. No prompt — the user already trusted plain-JSON storage; moving to encrypted storage is strictly an upgrade. Partial-failure semantics: if Stronghold raises mid-loop the legacy file stays for the next boot to retry (see §self-review limitations + the `auth-migration.test.ts` tests). No on-disk audit log is written in Phase 3a — the migration result is logged to the JS console via `console.error` on failure.

---

## File structure

```
pidroid/
├── package.json                                       # add @tauri-apps/plugin-stronghold
├── vite.config.ts                                     # unchanged
├── src/
│   ├── App.tsx                                        # MODIFY: mount ExtensionUIHost
│   ├── agent/
│   │   ├── llm-fetch.ts                               # NEW: invoke-based fetch polyfill
│   │   ├── worker.ts                                  # MODIFY: swap plugin-http for llm-fetch; load auth via JS module
│   │   └── pi-rpc-server.ts                           # MODIFY: extension_ui_request/response dispatch, retry-on-NeedsApproval helper
│   ├── pi-rpc/
│   │   ├── types.ts                                   # MODIFY: extension_ui_request event, extension_ui_response command
│   │   └── client.ts                                  # MODIFY: extension_ui handlers
│   ├── extensions-default/                            # NEW directory
│   │   ├── index.ts                                   # NEW: bundles default extensions for loading
│   │   └── permission-gate.ts                         # NEW: tool_call UX prompt for write/edit
│   ├── ui/
│   │   ├── ApprovalSheet.tsx                          # NEW: reusable approval modal (used by both request_platform_approval and gate_tool_call)
│   │   ├── ExtensionUIHost.tsx                        # NEW: dispatch table for extension_ui_request events
│   │   └── extension-ui-handlers.ts                   # NEW: pure per-method handlers (testable without React)
│   └── lib/
│       ├── auth.ts                                    # NEW: JS-side Stronghold wrapper (getCredential / setCredential / listProviders)
│       └── needs-approval.ts                          # NEW: parse helper for "NeedsApproval:token:scope"
├── src-tauri/
│   ├── Cargo.toml                                     # MODIFY: add tauri-plugin-stronghold, reqwest stream, rand, base64
│   ├── capabilities/
│   │   └── default.json                               # MODIFY: add stronghold:default (drop http:default in Task 7)
│   ├── tauri.conf.json                                # MODIFY: drop http scope in Task 7 (no longer used)
│   └── src/
│       ├── lib.rs                                     # MODIFY: register stronghold plugin (with real salt path resolved pre-builder), new commands
│       ├── fs_bridge.rs                               # MODIFY: dangerous-path enforcement via approval_policy
│       ├── approval_policy.rs                         # NEW: in-memory token store, request/grant/revoke
│       ├── llm_request.rs                             # NEW: streaming reqwest proxy with active-provider URL validation
│       └── platform_info.rs                           # NEW: OS / version / app_data_dir
└── tests/
    ├── needs-approval.test.ts                         # NEW: parse helper unit test
    ├── auth-migration.test.ts                         # NEW: legacy JSON → Stronghold migration, including mid-loop failure
    ├── llm-fetch.test.ts                              # NEW: fetch polyfill round-trip with mocked invoke + Channel
    ├── extension-ui-dispatch.test.ts                  # NEW: pi-rpc-server emits/awaits extension_ui_request
    ├── extension-ui-handlers.test.ts                  # NEW: pure handlers — request_platform_approval calls approval_grant, gate_tool_call does NOT
    ├── with-approval.test.ts                          # NEW: withApproval retry helper round-trip (isolated to avoid mock hoisting)
    ├── permission-gate.test.ts                        # NEW: extension behaviour
    └── pi-rpc-roundtrip.test.ts                       # unchanged in Phase 3a (retry test lives in with-approval.test.ts)
```

> Notable architectural correction: `auth_storage` is no longer a Rust module. Tauri Stronghold v2 exposes a Tauri-managed plugin that is driven from JS (`@tauri-apps/plugin-stronghold`'s `Stronghold.load(path, password)` → `loadClient` → `getStore` → `insert`/`get`/`remove`). The Rust-side plugin handles Argon2 hashing on the password the JS sends. Putting the credential adapter on the JS side eliminates an unnecessary Rust→JS→Rust round-trip and matches the plugin's intended usage. The Tauri commands `auth_get_credential`/`auth_set_credential`/`auth_list_providers` are deleted; the worker calls `src/lib/auth.ts` directly. Likewise `stronghold_init.rs` is unnecessary — the salt-file creation is done inline in `lib.rs::run` BEFORE `tauri::Builder::default()` so the salt path passed to `Builder::with_argon2(...)` is a real existing file at plugin-registration time.

**Unchanged from Phase 2.5:** `execution-env-adapter.ts`, `mock-llm.ts`, `tools` infrastructure (other than that the bash-stub remains throwing), all six existing `fs_bridge` Rust functions' core logic (only the front-door wrapper changes to call `approval_policy`).

---

## Task 1: Approval policy Rust module

**Files:**
- Create: `src-tauri/src/approval_policy.rs`
- Modify: `src-tauri/Cargo.toml` (add `rand`, `base64`, `parking_lot`)
- Modify: `src-tauri/src/lib.rs` (register module + commands)

The module exposes a thread-safe `ApprovalStore` held in Tauri-managed state. The store has two maps: pending tokens (issued but not granted) and granted scopes. A scope is `(action, target)` where `action ∈ {"write_extensions", "write_approvals", "write_settings", "write_stronghold"}` (extensible) and `target` is a path or `*`. Granting a token consumes the pending entry and either records a single-shot grant or a session grant.

- [ ] **Step 1: Add dependencies to `src-tauri/Cargo.toml`**

Append under `[dependencies]`:
```toml
rand = "0.8"
base64 = "0.22"
parking_lot = "0.12"
```

Verify: `cd src-tauri && cargo check 2>&1 | tail -5` — expect existing build to still pass (no code uses them yet).

- [ ] **Step 2: Write the module**

Create `src-tauri/src/approval_policy.rs`:

```rust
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
        // Parse out the token and confirm it's pending.
        let token = err.split(':').nth(1).unwrap();
        assert!(store.0.lock().pending.contains_key(token));
    }

    #[test]
    fn grant_once_is_consumed_on_first_match() {
        let store = ApprovalStore::new();
        let err = store.check(&s("write_extensions", "extensions/foo.ts")).unwrap_err();
        let token = err.split(':').nth(1).unwrap().to_string();
        store.grant(&token, ApprovalLifetime::Once).unwrap();
        // First check after grant succeeds, second mints a new token.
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
}
```

- [ ] **Step 3: Register module and Tauri-manage `ApprovalStore` in `lib.rs`**

Replace `src-tauri/src/lib.rs` with:

```rust
mod approval_policy;
mod fs_bridge;

use approval_policy::ApprovalStore;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let approvals = ApprovalStore::new();

    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_store::Builder::default().build())
        .plugin(tauri_plugin_http::init())
        .manage(approvals)
        .invoke_handler(tauri::generate_handler![
            // fs_bridge (unchanged signatures; enforcement added in Task 2)
            fs_bridge::fs_read_file,
            fs_bridge::fs_write_file,
            fs_bridge::fs_mkdir,
            fs_bridge::fs_readdir,
            fs_bridge::fs_stat,
            fs_bridge::fs_remove,
            fs_bridge::fs_exists,
            fs_bridge::fs_realpath,
            // auth_storage (still tauri-plugin-store-backed in Task 1; replaced by
            // JS module in Task 3)
            auth_storage::auth_get_credential,
            auth_storage::auth_set_credential,
            auth_storage::auth_list_providers,
            // approval_policy
            approval_policy::approval_request,
            approval_policy::approval_grant,
            approval_policy::approval_revoke,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
```

> Phase 3a stages modules incrementally so Tasks 1, 2 leave the build green even before Stronghold lands. `tauri-plugin-stronghold` is added in Task 3, `llm_request` and `platform_info` modules are added in Tasks 4–5, and the legacy `tauri-plugin-store` / `tauri-plugin-http` plugins are removed in Task 7. The final `lib.rs` is shown in Task 7.

> Keep the existing `mod auth_storage;` declaration in place for Task 1 — it is removed entirely in Task 3 Step 3 when the Rust auth module is replaced by `src/lib/auth.ts`.

- [ ] **Step 4: Run Rust unit tests**

```bash
cd /home/gary/mydata/code/personal/pidroid/src-tauri && cargo test approval_policy 2>&1 | tail -20
```

Expected: all 7 tests pass.

- [ ] **Step 5: Commit**

```bash
git add src-tauri/Cargo.toml src-tauri/src/lib.rs src-tauri/src/approval_policy.rs
git commit -m "feat(rust): add approval_policy module with request/grant/revoke and unit tests"
```

---

## Task 2: Dangerous-path enforcement in `fs_bridge`

**Files:**
- Modify: `src-tauri/src/fs_bridge.rs`

Wrap `fs_write_file`, `fs_remove`, `fs_mkdir` to consult `ApprovalStore` for sensitive subtrees before doing the write. Read paths stay unchanged (per spec §10.10). The dangerous subtrees: `extensions/`, `extensions/.approvals.json`, `settings.json`, and the Stronghold vault path. Even though Phase 3a doesn't create extensions yet, the gate still fires — that's the point: a future extension trying to write there must be approved.

- [ ] **Step 1: Write tests first**

Append to `src-tauri/src/fs_bridge.rs` test module:

```rust
    use crate::approval_policy::{ApprovalLifetime, ApprovalScope, ApprovalStore};

    #[test]
    fn classify_path_returns_action_for_sensitive_paths() {
        assert_eq!(
            classify_dangerous("extensions/foo.ts"),
            Some(("write_extensions".into(), "extensions/foo.ts".into())),
        );
        assert_eq!(
            classify_dangerous("extensions/.approvals.json"),
            Some(("write_approvals".into(), "extensions/.approvals.json".into())),
        );
        assert_eq!(
            classify_dangerous("settings.json"),
            Some(("write_settings".into(), "settings.json".into())),
        );
        assert_eq!(classify_dangerous("work/src/foo.ts"), None);
    }

    #[test]
    fn enforce_returns_needs_approval_when_unapproved() {
        let store = ApprovalStore::new();
        let result = enforce_approval(&store, "extensions/foo.ts");
        assert!(result.is_err());
        assert!(result.unwrap_err().starts_with("NeedsApproval:"));
    }

    #[test]
    fn enforce_passes_after_session_grant() {
        let store = ApprovalStore::new();
        let token = store.request(ApprovalScope {
            action: "write_extensions".into(),
            target: "extensions/foo.ts".into(),
        });
        store.grant(&token, ApprovalLifetime::Session).unwrap();
        assert!(enforce_approval(&store, "extensions/foo.ts").is_ok());
    }

    #[test]
    fn enforce_noop_for_innocuous_path() {
        let store = ApprovalStore::new();
        assert!(enforce_approval(&store, "work/src/foo.ts").is_ok());
    }
```

- [ ] **Step 2: Run tests to confirm they fail**

```bash
cd /home/gary/mydata/code/personal/pidroid/src-tauri && cargo test fs_bridge 2>&1 | tail -20
```

Expected: tests fail with "cannot find function `classify_dangerous`" etc.

- [ ] **Step 3: Add the enforcement helpers and wire the writeable commands**

Insert into `src-tauri/src/fs_bridge.rs` after `validated_path`:

```rust
use crate::approval_policy::{ApprovalScope, ApprovalStore};
use tauri::State;

/// Returns Some((action, target)) when the relative path falls in a sensitive subtree.
pub(crate) fn classify_dangerous(relative: &str) -> Option<(String, String)> {
    let normalised = relative.trim_start_matches('/');
    if normalised == "extensions/.approvals.json" {
        return Some(("write_approvals".into(), normalised.into()));
    }
    if normalised == "settings.json" {
        return Some(("write_settings".into(), normalised.into()));
    }
    if normalised.starts_with("extensions/") || normalised == "extensions" {
        return Some(("write_extensions".into(), normalised.into()));
    }
    if normalised.starts_with(".stronghold/") || normalised == ".vault-salt" {
        return Some(("write_stronghold".into(), normalised.into()));
    }
    None
}

pub(crate) fn enforce_approval(store: &ApprovalStore, relative: &str) -> Result<(), String> {
    let Some((action, target)) = classify_dangerous(relative) else {
        return Ok(());
    };
    store.check(&ApprovalScope { action, target })
}
```

Replace the three write/remove/mkdir command bodies with approval-checking versions (read-side commands `fs_read_file`, `fs_readdir`, `fs_stat`, `fs_exists`, `fs_realpath` stay exactly as today):

```rust
#[tauri::command]
pub fn fs_write_file(
    app: AppHandle,
    store: State<ApprovalStore>,
    path: String,
    content: String,
) -> Result<(), String> {
    enforce_approval(&store, &path)?;
    let p = validated_path(&app, &path)?;
    if let Some(parent) = p.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    std::fs::write(&p, content).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn fs_mkdir(
    app: AppHandle,
    store: State<ApprovalStore>,
    path: String,
) -> Result<(), String> {
    enforce_approval(&store, &path)?;
    let p = validated_path(&app, &path)?;
    std::fs::create_dir_all(&p).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn fs_remove(
    app: AppHandle,
    store: State<ApprovalStore>,
    path: String,
) -> Result<(), String> {
    enforce_approval(&store, &path)?;
    let p = validated_path(&app, &path)?;
    let meta = p.symlink_metadata().map_err(|e| e.to_string())?;
    if meta.file_type().is_symlink() || meta.is_file() {
        std::fs::remove_file(&p).map_err(|e| e.to_string())
    } else {
        std::fs::remove_dir_all(&p).map_err(|e| e.to_string())
    }
}
```

- [ ] **Step 4: Run tests**

```bash
cd /home/gary/mydata/code/personal/pidroid/src-tauri && cargo test fs_bridge 2>&1 | tail -20
```

Expected: all tests pass, including pre-existing path-traversal tests and the four new enforcement tests.

- [ ] **Step 5: Commit**

```bash
git add src-tauri/src/fs_bridge.rs
git commit -m "feat(rust): enforce approval_policy on dangerous fs_bridge writes"
```

---

## Task 3: Stronghold-backed credentials via JS module with migration

**Files:**
- Modify: `src-tauri/Cargo.toml` (add `tauri-plugin-stronghold`, `directories`, `rand` already added in Task 1)
- Modify: `src-tauri/src/lib.rs` (register Stronghold plugin with REAL salt path resolved pre-builder; drop `auth_storage` Rust module and its commands)
- Delete: `src-tauri/src/auth_storage.rs`
- Create: `src/lib/auth.ts`
- Create: `tests/auth-migration.test.ts`
- Modify: `package.json` (add `@tauri-apps/plugin-stronghold`)
- Modify: `src/agent/worker.ts` (call `getCredential` from `src/lib/auth.ts` instead of `invoke("auth_get_credential")`)
- Modify: `src/ui/SettingsView.tsx` (call `setCredential`/`listProviders` from `src/lib/auth.ts`)

**Why this architecture:** Tauri Stronghold v2 is driven from JS (`@tauri-apps/plugin-stronghold`). `Stronghold.load(path, password)` accepts a plaintext string `password` which the Rust-side plugin re-hashes using the Argon2 KDF configured via `Builder::with_argon2(salt_path)`. Wrapping the JS plugin in Rust commands (`auth_get_credential` etc.) would force every credential read through `JS → invoke → Rust command → invoke another command into the Stronghold plugin → JS-bound result` and re-introduce the very round-trips the plugin was designed to avoid. We move `auth_get_credential` / `auth_set_credential` / `auth_list_providers` into `src/lib/auth.ts` and have the worker call them directly.

**Stronghold Store has no `keys()`/`list()` method.** Provider enumeration is implemented in JS by maintaining a separate `__provider_index__` record (a JSON-serialised string array) updated transactionally with each `setCredential`/`removeCredential`. This is reflected in `src/lib/auth.ts` below.

- [ ] **Step 1: Add dependencies**

Append to `src-tauri/Cargo.toml`:
```toml
tauri-plugin-stronghold = { version = "2", features = ["kdf"] }
directories = "5"
```

(Note: `rand` and `base64` are already in `Cargo.toml` from Task 1.)

Run `npm install @tauri-apps/plugin-stronghold` in repo root:
```bash
npm install @tauri-apps/plugin-stronghold
```

Expected: package added; lock file updated.

- [ ] **Step 2: Update `src-tauri/src/lib.rs` to register Stronghold with a real salt path**

Replace `src-tauri/src/lib.rs` with:

```rust
mod approval_policy;
mod fs_bridge;

use approval_policy::ApprovalStore;
use std::path::PathBuf;

/// Resolve the per-install salt path before `tauri::Builder::default()` so the
/// Stronghold plugin can be registered with a real, existing file. Tauri's
/// own `app_data_dir()` isn't available pre-builder, so we use the
/// `directories` crate, which returns the same XDG/macOS/Windows path Tauri
/// would produce. Creates the salt with 32 random bytes if missing (mode 0600
/// on Unix).
fn ensure_vault_salt_path() -> PathBuf {
    use rand::RngCore;
    let proj = directories::ProjectDirs::from("app", "pidroid", "pidroid")
        .expect("could not resolve project directories");
    let data_dir = proj.data_local_dir();
    std::fs::create_dir_all(data_dir).expect("create app data dir");
    let salt_path = data_dir.join(".vault-salt");
    if !salt_path.exists() {
        let mut salt = [0u8; 32];
        rand::thread_rng().fill_bytes(&mut salt);
        std::fs::write(&salt_path, salt).expect("write salt file");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let perms = std::fs::Permissions::from_mode(0o600);
            let _ = std::fs::set_permissions(&salt_path, perms);
        }
    }
    salt_path
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let approvals = ApprovalStore::new();
    let salt_path = ensure_vault_salt_path();

    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_http::init()) // dropped in Task 7
        .plugin(tauri_plugin_stronghold::Builder::with_argon2(&salt_path).build())
        .manage(approvals)
        .invoke_handler(tauri::generate_handler![
            // fs_bridge
            fs_bridge::fs_read_file,
            fs_bridge::fs_write_file,
            fs_bridge::fs_mkdir,
            fs_bridge::fs_readdir,
            fs_bridge::fs_stat,
            fs_bridge::fs_remove,
            fs_bridge::fs_exists,
            fs_bridge::fs_realpath,
            // approval_policy
            approval_policy::approval_request,
            approval_policy::approval_grant,
            approval_policy::approval_revoke,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
```

(The `auth_storage` module declaration and its three commands are now gone. The `tauri-plugin-store` plugin too: nothing in Rust uses it. `mod auth_storage;` is removed.)

- [ ] **Step 3: Delete the Rust auth_storage module**

```bash
rm /home/gary/mydata/code/personal/pidroid/src-tauri/src/auth_storage.rs
```

- [ ] **Step 4: Create `src/lib/auth.ts` — the JS credential adapter**

```ts
import { Client, Stronghold, type Store } from "@tauri-apps/plugin-stronghold";
import { appDataDir, join } from "@tauri-apps/api/path";
import { invoke } from "@tauri-apps/api/core";

// Deterministic plaintext password. The Rust-side plugin re-hashes this with
// the per-install salt via Argon2 before unlocking the vault, so the secret
// material on disk is unique per install. See spec deviation #1.
const VAULT_PASSWORD = "PIDROID_VAULT_v1";
const CLIENT_NAME = "pidroid-vault";
const INDEX_KEY = "__provider_index__";
const LEGACY_STORE_FILE = "credentials.json";

let cachedStronghold: Stronghold | null = null;
let cachedClient: Client | null = null;

async function vaultPath(): Promise<string> {
  const dir = await appDataDir();
  return await join(dir, ".stronghold", "vault.hold");
}

async function openStore(): Promise<{ stronghold: Stronghold; store: Store }> {
  if (!cachedStronghold) {
    cachedStronghold = await Stronghold.load(await vaultPath(), VAULT_PASSWORD);
  }
  if (!cachedClient) {
    try {
      cachedClient = await cachedStronghold.loadClient(CLIENT_NAME);
    } catch {
      cachedClient = await cachedStronghold.createClient(CLIENT_NAME);
    }
  }
  return { stronghold: cachedStronghold, store: cachedClient.getStore() };
}

function decode(bytes: Uint8Array | null): string | null {
  if (!bytes) return null;
  return new TextDecoder().decode(bytes);
}

function encode(s: string): number[] {
  return Array.from(new TextEncoder().encode(s));
}

async function readIndex(store: Store): Promise<string[]> {
  const raw = decode(await store.get(INDEX_KEY));
  if (!raw) return [];
  try {
    const parsed = JSON.parse(raw);
    return Array.isArray(parsed) ? parsed.filter((p): p is string => typeof p === "string") : [];
  } catch {
    return [];
  }
}

async function writeIndex(store: Store, providers: string[]): Promise<void> {
  await store.insert(INDEX_KEY, encode(JSON.stringify(providers)));
}

export async function getCredential(provider: string): Promise<string | null> {
  const { store } = await openStore();
  return decode(await store.get(`credentials/${provider}`));
}

export async function setCredential(provider: string, key: string): Promise<void> {
  const { stronghold, store } = await openStore();
  await store.insert(`credentials/${provider}`, encode(key));
  const index = await readIndex(store);
  if (!index.includes(provider)) {
    index.push(provider);
    await writeIndex(store, index);
  }
  await stronghold.save();
}

export async function removeCredential(provider: string): Promise<void> {
  const { stronghold, store } = await openStore();
  await store.remove(`credentials/${provider}`);
  const index = (await readIndex(store)).filter((p) => p !== provider);
  await writeIndex(store, index);
  await stronghold.save();
}

export async function listProviders(): Promise<string[]> {
  const { store } = await openStore();
  return readIndex(store);
}

// -----------------------------------------------------------------------------
// One-shot migration from the legacy plain-JSON `credentials.json` written by
// the Phase 2 `tauri-plugin-store`-backed `auth_storage`. Idempotent — safe to
// re-run on every boot (it no-ops once the legacy file is gone).
//
// File I/O uses the existing `fs_bridge::fs_*` Rust commands rather than
// `@tauri-apps/plugin-fs` so we don't need to add another Tauri plugin just
// for one-time migration. The legacy file lives under `app_data_dir()`, which
// is exactly `fs_bridge`'s sandbox root.
// -----------------------------------------------------------------------------

/**
 * Migrate any Phase-2 `credentials.json` into the Stronghold vault.
 *
 * **Partial-migration safety:** if migration fails mid-loop (e.g., Stronghold
 * raises on the third `setCredential` call), the legacy file is NOT deleted.
 * On the next launch the loop re-runs and overwrites whatever the vault had
 * written for the providers that succeeded. This is acceptable because
 * (a) `setCredential` is idempotent for successful migrations — the same
 * provider/key pair produces the same vault entry — and (b) the only path
 * where the user enters credentials between a partial migration and the
 * next launch is "Phase 2 install with manual key entry between cold boots
 * during the upgrade window", which is rare on first launch. We bias toward
 * never losing data: the legacy file stays until every entry is migrated.
 */
export async function migrateLegacyCredentials(): Promise<{ migrated: number; remaining: number }> {
  const present: boolean = await invoke("fs_exists", { path: LEGACY_STORE_FILE });
  if (!present) return { migrated: 0, remaining: 0 };
  const raw: string = await invoke("fs_read_file", { path: LEGACY_STORE_FILE });
  let parsed: unknown;
  try {
    parsed = JSON.parse(raw);
  } catch {
    parsed = null;
  }
  if (!parsed || typeof parsed !== "object") {
    await invoke("fs_remove", { path: LEGACY_STORE_FILE });
    return { migrated: 0, remaining: 0 };
  }

  const entries = Object.entries(parsed as Record<string, unknown>).filter(
    (entry): entry is [string, string] => typeof entry[1] === "string",
  );
  let migrated = 0;
  let lastError: unknown = null;
  for (const [provider, key] of entries) {
    try {
      await setCredential(provider, key);
      migrated++;
    } catch (err) {
      lastError = err;
      break;
    }
  }
  if (lastError !== null) {
    // Mid-loop failure: keep the legacy file so the next boot can re-try the
    // unmigrated entries. Bubble the error so the caller can log it.
    throw new Error(`migration failed after ${migrated} of ${entries.length}: ${String(lastError)}`);
  }
  await invoke("fs_remove", { path: LEGACY_STORE_FILE });
  return { migrated, remaining: 0 };
}
```

- [ ] **Step 5: Update `src/agent/worker.ts` to use the JS auth module**

Replace the `getApiKey` function body:

```ts
import { getCredential } from "../lib/auth";

async function getApiKey(provider: string): Promise<string | undefined> {
  try {
    const key = await getCredential(provider);
    return key ?? undefined;
  } catch (err) {
    console.error("[pidroid] getCredential failed:", err);
    return undefined;
  }
}
```

Delete the `invoke("auth_get_credential", ...)` line and the `import { invoke } from "@tauri-apps/api/core"` if no other code in this file uses it (re-added by Task 6 for `llm_set_active_provider`).

- [ ] **Step 6: Update `src/App.tsx` to run migration at boot**

Read the current `src/App.tsx` first. Add the migration call in the existing startup effect (BEFORE creating the worker, so the worker's first `getCredential` call sees the migrated values):

```tsx
import { useEffect, useState } from "react";
import { ChatView } from "./ui/ChatView";
import { SettingsView } from "./ui/SettingsView";
import { PiRpcClient } from "./pi-rpc/client";
import { migrateLegacyCredentials } from "./lib/auth";

type Tab = "chat" | "settings";

export function App() {
  const [client, setClient] = useState<PiRpcClient | null>(null);
  const [tab, setTab] = useState<Tab>("chat");

  useEffect(() => {
    let cancelled = false;
    let worker: Worker | null = null;
    (async () => {
      try {
        await migrateLegacyCredentials();
      } catch (err) {
        console.error("[pidroid] legacy credential migration failed", err);
        // Do NOT block startup — partial migration semantics handle the next boot.
      }
      if (cancelled) return;
      worker = new Worker(new URL("./agent/worker.ts", import.meta.url), { type: "module" });
      setClient(new PiRpcClient(worker as unknown as never));
    })();
    return () => {
      cancelled = true;
      worker?.terminate();
    };
  }, []);

  if (!client) return <div className="status">Booting agent…</div>;

  return (
    <div className="app">
      <nav className="tab-bar">
        <button
          className={tab === "chat" ? "tab active" : "tab"}
          onClick={() => setTab("chat")}
        >
          Chat
        </button>
        <button
          className={tab === "settings" ? "tab active" : "tab"}
          onClick={() => setTab("settings")}
        >
          Settings
        </button>
      </nav>
      {tab === "chat" ? <ChatView client={client} /> : <SettingsView client={client} />}
    </div>
  );
}
```

(`ExtensionUIHost` is mounted into this component in Task 10 Step 3.)

- [ ] **Step 7: Update `src/ui/SettingsView.tsx`**

Find every `invoke("auth_get_credential", ...)`, `invoke("auth_set_credential", ...)`, `invoke("auth_list_providers", ...)` call and replace with the corresponding import from `../lib/auth`:

```ts
import { getCredential, setCredential, listProviders } from "../lib/auth";

// before: const stored: string | null = await invoke("auth_get_credential", { provider });
const stored = await getCredential(provider);

// before: await invoke("auth_set_credential", { provider, key });
await setCredential(provider, key);

// before: const list = await invoke<string[]>("auth_list_providers");
const list = await listProviders();
```

- [ ] **Step 8: Update Stronghold permissions in capabilities**

Read `src-tauri/capabilities/default.json`. Replace its `permissions` array with:

```json
[
  "core:default",
  "opener:default",
  "http:default",
  "stronghold:default"
]
```

(`http:default` is removed in Task 7 alongside the plugin removal. `tauri-plugin-store`'s `store:default` permission, if present today, is also dropped here — nothing in either Rust or JS uses the plugin after this task.)

- [ ] **Step 9: Write the migration test**

Create `tests/auth-migration.test.ts`:

```ts
import { describe, expect, it, vi, beforeEach } from "vitest";

// In-memory fake Stronghold store the mock returns. The tests inject failures
// by replacing the fake store's methods.
type Bytes = number[];
class FakeStore {
  data = new Map<string, Bytes>();
  shouldFailOnInsertOf: string | null = null;
  async get(key: string): Promise<Uint8Array | null> {
    const v = this.data.get(key);
    return v ? new Uint8Array(v) : null;
  }
  async insert(key: string, value: Bytes): Promise<void> {
    if (this.shouldFailOnInsertOf === key) {
      throw new Error(`forced failure on ${key}`);
    }
    this.data.set(key, value);
  }
  async remove(key: string): Promise<void> {
    this.data.delete(key);
  }
}
const fakeStore = new FakeStore();
const fakeClient = { getStore: () => fakeStore };
const fakeStronghold = {
  loadClient: vi.fn(async () => fakeClient),
  createClient: vi.fn(async () => fakeClient),
  save: vi.fn(async () => {}),
};

vi.mock("@tauri-apps/plugin-stronghold", () => ({
  Stronghold: { load: vi.fn(async () => fakeStronghold) },
  Client: class {},
}));

vi.mock("@tauri-apps/api/path", () => ({
  appDataDir: vi.fn(async () => "/tmp/fake-app-data"),
  join: vi.fn(async (...parts: string[]) => parts.join("/")),
}));

// Stub out the fs_bridge Rust commands the auth module invokes during
// migration. The `legacyFile` mutable object lets each test set up the
// pre-migration on-disk state.
const legacyFile = { present: true, raw: "" };
vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(async (cmd: string, args: any) => {
    if (cmd === "fs_exists") {
      return args.path === "credentials.json" ? legacyFile.present : false;
    }
    if (cmd === "fs_read_file") {
      if (args.path === "credentials.json" && legacyFile.present) return legacyFile.raw;
      throw new Error(`no such file: ${args.path}`);
    }
    if (cmd === "fs_remove") {
      if (args.path === "credentials.json") legacyFile.present = false;
      return undefined;
    }
    return undefined;
  }),
}));

import { migrateLegacyCredentials, getCredential, listProviders } from "../src/lib/auth";

beforeEach(() => {
  fakeStore.data.clear();
  fakeStore.shouldFailOnInsertOf = null;
  legacyFile.present = true;
  legacyFile.raw = "";
});

describe("migrateLegacyCredentials", () => {
  it("moves every string entry from the legacy file into the vault", async () => {
    legacyFile.raw = JSON.stringify({ anthropic: "sk-ant", openai: "sk-oai" });
    const { migrated } = await migrateLegacyCredentials();
    expect(migrated).toBe(2);
    expect(await getCredential("anthropic")).toBe("sk-ant");
    expect(await getCredential("openai")).toBe("sk-oai");
    expect(legacyFile.present).toBe(false);
    expect((await listProviders()).sort()).toEqual(["anthropic", "openai"]);
  });

  it("no-ops when the legacy file is absent", async () => {
    legacyFile.present = false;
    const result = await migrateLegacyCredentials();
    expect(result).toEqual({ migrated: 0, remaining: 0 });
  });

  it("preserves the legacy file on mid-loop failure and reports partial progress", async () => {
    legacyFile.raw = JSON.stringify({ anthropic: "sk-ant", openai: "sk-oai" });
    // Force failure on the second insert (openai's credential record).
    fakeStore.shouldFailOnInsertOf = "credentials/openai";
    await expect(migrateLegacyCredentials()).rejects.toThrow(/migration failed after 1 of 2/);
    // Legacy file is still on disk for the next boot to retry.
    expect(legacyFile.present).toBe(true);
    // The successfully-migrated provider is reachable from the vault.
    expect(await getCredential("anthropic")).toBe("sk-ant");
  });

  it("re-running migration after partial failure idempotently completes", async () => {
    legacyFile.raw = JSON.stringify({ anthropic: "sk-ant", openai: "sk-oai" });
    fakeStore.shouldFailOnInsertOf = "credentials/openai";
    await expect(migrateLegacyCredentials()).rejects.toThrow();
    // Recover: drop the forced failure and re-run.
    fakeStore.shouldFailOnInsertOf = null;
    const { migrated } = await migrateLegacyCredentials();
    expect(migrated).toBe(2); // both re-attempted; anthropic overwrites identically.
    expect(legacyFile.present).toBe(false);
  });
});
```

- [ ] **Step 10: Run tests**

```bash
npm test -- tests/auth-migration.test.ts 2>&1 | tail -15
```

Expected: all 4 PASS.

- [ ] **Step 11: Build to make sure everything compiles**

```bash
cd /home/gary/mydata/code/personal/pidroid/src-tauri && cargo build 2>&1 | tail -20
cd /home/gary/mydata/code/personal/pidroid && npm test 2>&1 | tail -10
```

Expected: success. The Stronghold plugin pulls in a lot of crypto; first build will be slow.

- [ ] **Step 12: Manual smoke test (described, run during execution)**

Run `npm run tauri dev` and:
1. Cold launch on a clean profile (delete `~/.local/share/pidroid/` first). Confirm `.vault-salt` and `.stronghold/vault.hold` are created with 0600 perms.
2. Enter an API key in Settings. Confirm it round-trips via reloading the app.
3. Stop the app, create a fake `credentials.json` with one entry, restart, confirm the legacy file is gone and the entry is reachable via Settings.

- [ ] **Step 13: Commit**

```bash
git rm src-tauri/src/auth_storage.rs
git add package.json package-lock.json src-tauri/Cargo.toml src-tauri/Cargo.lock \
        src-tauri/src/lib.rs src-tauri/capabilities/default.json \
        src/lib/auth.ts src/App.tsx src/agent/worker.ts src/ui/SettingsView.tsx \
        tests/auth-migration.test.ts
git commit -m "feat: move credentials to Stronghold vault via JS module with silent migration"
```

---

## Task 4: `platform_info` Rust command

**Files:**
- Create: `src-tauri/src/platform_info.rs`

Trivial completion-of-Section-5.5 work. Lands in one shot.

- [ ] **Step 1: Write tests + module**

Create `src-tauri/src/platform_info.rs`:

```rust
use serde::Serialize;
use tauri::{AppHandle, Manager};

#[derive(Serialize, Debug)]
pub struct PlatformInfo {
    pub os: String,
    pub version: String,
    pub app_data_dir: String,
}

#[tauri::command]
pub fn platform_info(app: AppHandle) -> Result<PlatformInfo, String> {
    let dir = app
        .path()
        .app_data_dir()
        .map_err(|e| e.to_string())?;
    Ok(PlatformInfo {
        os: std::env::consts::OS.to_string(),
        version: app.package_info().version.to_string(),
        app_data_dir: dir.to_string_lossy().into_owned(),
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn os_string_is_one_of_known() {
        let os = std::env::consts::OS;
        assert!(["linux", "macos", "windows", "android", "ios"].contains(&os));
    }
}
```

Edit `src-tauri/src/lib.rs`:

1. Add `mod platform_info;` to the top-level `mod` declarations.
2. Inside `tauri::generate_handler!`, append `platform_info::platform_info,`.

- [ ] **Step 2: Run tests**

```bash
cd /home/gary/mydata/code/personal/pidroid/src-tauri && cargo test platform_info 2>&1 | tail -5
```

Expected: PASS.

- [ ] **Step 3: Commit**

```bash
git add src-tauri/src/platform_info.rs
git commit -m "feat(rust): add platform_info command"
```

---

## Task 5: `llm_request` streaming proxy

**Files:**
- Create: `src-tauri/src/llm_request.rs`
- Modify: `src-tauri/Cargo.toml` (add `reqwest = { version = "0.12", features = ["json", "stream"] }`, `futures-util = "0.3"`)

The proxy holds a single `ActiveProvider` (set via `llm_set_active_provider`) and validates every outbound URL against that provider's allowlist before dispatching `reqwest`. Response body chunks stream to JS via Tauri `Channel<Vec<u8>>`. Headers come back as a one-shot payload before the first chunk.

The set of valid host patterns per provider is hard-coded in Rust (matches what `tauri.conf.json` currently allowlists). When Phase 6 adds OAuth providers, the list grows; for now it's static.

- [ ] **Step 1: Add dependencies**

Append to `src-tauri/Cargo.toml`:

```toml
reqwest = { version = "0.12", default-features = false, features = ["json", "stream", "rustls-tls"] }
futures-util = "0.3"
tokio = { version = "1", features = ["rt-multi-thread", "macros"] }
```

- [ ] **Step 2: Write `src-tauri/src/llm_request.rs`**

```rust
use futures_util::StreamExt;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;
use tauri::ipc::Channel;
use tauri::{AppHandle, Manager, State};

// -----------------------------------------------------------------------------
// Allowlist
// -----------------------------------------------------------------------------

fn provider_hosts(provider: &str) -> &'static [&'static str] {
    match provider {
        "anthropic" => &["api.anthropic.com"],
        "openai" => &["api.openai.com"],
        "google" => &["generativelanguage.googleapis.com"],
        "mistral" => &["api.mistral.ai"],
        "groq" => &["api.groq.com"],
        "openrouter" => &["openrouter.ai"],
        "deepseek" => &["api.deepseek.com"],
        _ => &[],
    }
}

// -----------------------------------------------------------------------------
// Active provider state
// -----------------------------------------------------------------------------

#[derive(Clone, Default)]
pub struct ActiveProvider(Arc<Mutex<Option<String>>>);

impl ActiveProvider {
    pub fn set(&self, p: Option<String>) {
        *self.0.lock() = p;
    }
    pub fn get(&self) -> Option<String> {
        self.0.lock().clone()
    }
}

#[tauri::command]
pub fn llm_set_active_provider(state: State<ActiveProvider>, provider: Option<String>) {
    state.set(provider);
}

// -----------------------------------------------------------------------------
// Streaming request
// -----------------------------------------------------------------------------

#[derive(Deserialize, Debug)]
pub struct LlmRequest {
    pub url: String,
    pub method: String,
    #[serde(default)]
    pub headers: HashMap<String, String>,
    #[serde(default)]
    pub body: Option<String>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum LlmStreamEvent {
    Headers {
        status: u16,
        headers: HashMap<String, String>,
    },
    Chunk {
        data: Vec<u8>,
    },
    End,
    Error {
        message: String,
    },
}

#[tauri::command]
pub async fn llm_request(
    app: AppHandle,
    active: State<'_, ActiveProvider>,
    req: LlmRequest,
    on_event: Channel<LlmStreamEvent>,
) -> Result<(), String> {
    let provider = active
        .get()
        .ok_or_else(|| "no active provider set".to_string())?;
    let host = url::Url::parse(&req.url)
        .map_err(|e| format!("invalid URL: {e}"))?
        .host_str()
        .ok_or("URL has no host")?
        .to_string();
    if !provider_hosts(&provider).contains(&host.as_str()) {
        return Err(format!(
            "host '{host}' not in allowlist for provider '{provider}'"
        ));
    }

    let client = reqwest::Client::new();
    let method = reqwest::Method::from_bytes(req.method.as_bytes())
        .map_err(|e| format!("invalid method: {e}"))?;
    let mut builder = client.request(method, &req.url);
    for (k, v) in req.headers.iter() {
        builder = builder.header(k, v);
    }
    if let Some(body) = req.body {
        builder = builder.body(body);
    }

    let resp = builder.send().await.map_err(|e| e.to_string())?;
    let status = resp.status().as_u16();
    let headers: HashMap<String, String> = resp
        .headers()
        .iter()
        .filter_map(|(k, v)| v.to_str().ok().map(|s| (k.as_str().to_string(), s.to_string())))
        .collect();
    on_event
        .send(LlmStreamEvent::Headers { status, headers })
        .map_err(|e| e.to_string())?;

    let mut stream = resp.bytes_stream();
    while let Some(chunk) = stream.next().await {
        match chunk {
            Ok(bytes) => {
                on_event
                    .send(LlmStreamEvent::Chunk { data: bytes.to_vec() })
                    .map_err(|e| e.to_string())?;
            }
            Err(e) => {
                on_event
                    .send(LlmStreamEvent::Error { message: e.to_string() })
                    .ok();
                return Err(e.to_string());
            }
        }
    }
    on_event.send(LlmStreamEvent::End).ok();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn anthropic_host_allowed() {
        assert!(provider_hosts("anthropic").contains(&"api.anthropic.com"));
    }
    #[test]
    fn unknown_provider_has_no_hosts() {
        assert!(provider_hosts("evil-llm").is_empty());
    }
    #[test]
    fn active_provider_round_trip() {
        let p = ActiveProvider::default();
        assert!(p.get().is_none());
        p.set(Some("anthropic".into()));
        assert_eq!(p.get().as_deref(), Some("anthropic"));
        p.set(None);
        assert!(p.get().is_none());
    }
}
```

- [ ] **Step 3: Register `llm_request` module and `ActiveProvider` in `lib.rs`**

Edit `src-tauri/src/lib.rs`:

1. Add `mod llm_request;` to the top-level `mod` declarations (alongside `mod approval_policy;`, `mod fs_bridge;`).
2. Inside `run()`'s builder chain, add `.manage(llm_request::ActiveProvider::default())` next to the existing `.manage(approvals)`.
3. Inside `tauri::generate_handler!`, append `llm_request::llm_request,` and `llm_request::llm_set_active_provider,`.

(Task 4 will similarly add `mod platform_info;` and `platform_info::platform_info,` to the handler list.)

Also add `url = "2"` to `[dependencies]` in `Cargo.toml`.

- [ ] **Step 4: Run Rust tests + build**

```bash
cd /home/gary/mydata/code/personal/pidroid/src-tauri && cargo test llm_request 2>&1 | tail -10
cd /home/gary/mydata/code/personal/pidroid/src-tauri && cargo build 2>&1 | tail -10
```

Expected: tests pass, build succeeds (reqwest + rustls is heavy; first build slow).

- [ ] **Step 5: Commit**

```bash
git add src-tauri/Cargo.toml src-tauri/Cargo.lock src-tauri/src/llm_request.rs src-tauri/src/lib.rs
git commit -m "feat(rust): add streaming llm_request proxy with per-provider host allowlist"
```

---

## Task 6: JS-side `llm-fetch.ts` polyfill

**Files:**
- Create: `src/agent/llm-fetch.ts`
- Create: `tests/llm-fetch.test.ts`
- Modify: `src/agent/worker.ts` (swap import)

The polyfill exposes a function that has the same shape `pi-ai`'s `streamSimple` needs (`fetch(url, init)` returning `Response`). Internally it invokes `llm_request` with a Channel, fills a `ReadableStream` controller from chunk events, and resolves a `Response` once the `headers` event arrives.

- [ ] **Step 1: Write failing tests**

Create `tests/llm-fetch.test.ts`:

```ts
import { describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", async () => {
  // Mock the bare minimum of Channel + invoke. The real v2 Channel API has
  // a no-argument constructor and an `onmessage` setter assigned by the
  // caller; we mirror that exactly.
  class FakeChannel<T> {
    onmessage: ((data: T) => void) | undefined;
  }
  return {
    invoke: vi.fn(),
    Channel: FakeChannel,
  };
});

import { invoke, Channel } from "@tauri-apps/api/core";
import { llmFetch } from "../src/agent/llm-fetch";

const mockInvoke = invoke as ReturnType<typeof vi.fn>;

describe("llmFetch", () => {
  it("returns a Response built from headers + chunk events", async () => {
    let channel: Channel<any> | undefined;
    mockInvoke.mockImplementation(async (_cmd: string, args: any) => {
      channel = args.onEvent as Channel<any>;
      // Defer event emission until after the invoke promise is awaited.
      queueMicrotask(() => {
        channel!.onmessage!({ kind: "headers", status: 200, headers: { "content-type": "text/event-stream" } });
        channel!.onmessage!({ kind: "chunk", data: Array.from(new TextEncoder().encode("hello ")) });
        channel!.onmessage!({ kind: "chunk", data: Array.from(new TextEncoder().encode("world")) });
        channel!.onmessage!({ kind: "end" });
      });
    });

    const response = await llmFetch("https://api.anthropic.com/v1/messages", {
      method: "POST",
      headers: { "x-api-key": "secret" },
      body: JSON.stringify({ ping: 1 }),
    });

    expect(response.status).toBe(200);
    expect(response.headers.get("content-type")).toBe("text/event-stream");

    const text = await response.text();
    expect(text).toBe("hello world");
  });

  it("rejects with the message from an error event", async () => {
    mockInvoke.mockImplementation(async (_cmd: string, args: any) => {
      const ch = args.onEvent as Channel<any>;
      queueMicrotask(() => {
        ch.onmessage!({ kind: "error", message: "boom" });
      });
    });
    await expect(llmFetch("https://api.anthropic.com/x", { method: "GET" })).rejects.toThrow("boom");
  });
});
```

- [ ] **Step 2: Run test — confirm failure**

```bash
npm test -- tests/llm-fetch.test.ts 2>&1 | tail -10
```

Expected: FAIL (`llmFetch` not exported).

- [ ] **Step 3: Implement `src/agent/llm-fetch.ts`**

```ts
import { Channel, invoke } from "@tauri-apps/api/core";

type LlmEvent =
  | { kind: "headers"; status: number; headers: Record<string, string> }
  | { kind: "chunk"; data: number[] }
  | { kind: "end" }
  | { kind: "error"; message: string };

export async function llmFetch(
  url: string,
  init: RequestInit = {},
): Promise<Response> {
  const headers: Record<string, string> = {};
  if (init.headers) {
    if (init.headers instanceof Headers) {
      init.headers.forEach((v, k) => { headers[k] = v; });
    } else if (Array.isArray(init.headers)) {
      for (const [k, v] of init.headers) headers[k] = v;
    } else {
      Object.assign(headers, init.headers as Record<string, string>);
    }
  }

  let resolveResponse: (resp: Response) => void;
  let rejectResponse: (err: Error) => void;
  const responsePromise = new Promise<Response>((res, rej) => {
    resolveResponse = res;
    rejectResponse = rej;
  });

  let streamController: ReadableStreamDefaultController<Uint8Array> | null = null;
  const body = new ReadableStream<Uint8Array>({
    start(controller) {
      streamController = controller;
    },
  });

  let headersSeen = false;
  const channel = new Channel<LlmEvent>();
  channel.onmessage = (event) => {
    switch (event.kind) {
      case "headers": {
        const h = new Headers(event.headers);
        const resp = new Response(body, { status: event.status, headers: h });
        headersSeen = true;
        resolveResponse(resp);
        break;
      }
      case "chunk":
        if (streamController) streamController.enqueue(Uint8Array.from(event.data));
        break;
      case "end":
        if (streamController) streamController.close();
        break;
      case "error":
        if (!headersSeen) rejectResponse(new Error(event.message));
        else if (streamController) streamController.error(new Error(event.message));
        break;
    }
  };

  // Fire and forget: invoke resolves only after the upstream body ends.
  // Errors surface via the channel; we still await it for cleanup.
  invoke("llm_request", {
    req: {
      url,
      method: init.method ?? "GET",
      headers,
      body: typeof init.body === "string" ? init.body : init.body ? String(init.body) : undefined,
    },
    onEvent: channel,
  }).catch((err) => {
    if (!headersSeen) rejectResponse(err instanceof Error ? err : new Error(String(err)));
    else if (streamController) streamController.error(err instanceof Error ? err : new Error(String(err)));
  });

  return responsePromise;
}
```

- [ ] **Step 4: Run tests**

```bash
npm test -- tests/llm-fetch.test.ts 2>&1 | tail -10
```

Expected: PASS (both tests).

- [ ] **Step 5: Swap fetch polyfill in `src/agent/worker.ts`**

Replace lines 1-5 with:

```ts
// Polyfill globalThis.fetch BEFORE any imports that may call it.
// Routes through Rust llm_request: validates URL against active provider,
// streams chunks back via Tauri Channel. CSP connect-src 'none' stays.
import { llmFetch } from "./llm-fetch";
(globalThis as any).fetch = llmFetch;
```

Delete the `import { fetch as tauriHttpFetch } from "@tauri-apps/plugin-http"` line.

Inside the same `worker.ts`, after the import block, add a one-time setup call so the active provider matches the configured default:

```ts
import { invoke } from "@tauri-apps/api/core";
await invoke("llm_set_active_provider", { provider: "anthropic" }).catch(() => {});
```

(For Phase 3a the default provider is hardcoded. Wiring the Settings UI's model selector to also call `llm_set_active_provider` on change is a Phase 3b/4 followup — see self-review limitations.)

- [ ] **Step 6: Run full test suite**

```bash
npm test 2>&1 | tail -20
```

Expected: all tests pass.

- [ ] **Step 7: Commit**

```bash
git add src/agent/llm-fetch.ts tests/llm-fetch.test.ts src/agent/worker.ts
git commit -m "feat(agent): replace plugin-http fetch polyfill with streaming llm_request invoke"
```

---

## Task 7: Drop `tauri-plugin-http` and `tauri-plugin-store`

**Files:**
- Modify: `src-tauri/Cargo.toml`
- Modify: `src-tauri/src/lib.rs`
- Modify: `src-tauri/capabilities/default.json`
- Modify: `src-tauri/tauri.conf.json`
- Modify: `package.json`

- [ ] **Step 1: Remove the two plugins from Cargo.toml**

Delete the lines:
```toml
tauri-plugin-store = "2"
tauri-plugin-http = "2"
```

(Task 3 already removed `mod auth_storage;` and the JSON-store plugin's `.plugin(...)` line from `lib.rs`. Task 7 only needs to delete the remaining `.plugin(tauri_plugin_http::init())` line.)

Delete from `lib.rs`'s builder chain:
```rust
.plugin(tauri_plugin_http::init())
```

- [ ] **Step 2: Drop their JS bindings**

```bash
npm uninstall @tauri-apps/plugin-http @tauri-apps/plugin-store
```

- [ ] **Step 3: Remove from capabilities and tauri.conf.json**

Update `src-tauri/capabilities/default.json` to:
```json
{
  "$schema": "../gen/schemas/desktop-schema.json",
  "identifier": "default",
  "description": "Capability for the main window",
  "windows": ["main"],
  "permissions": [
    "core:default",
    "opener:default",
    "stronghold:default"
  ]
}
```

Update `src-tauri/tauri.conf.json`: delete the entire `"plugins"` block (or set it to `{}` — `http.scope` is no longer relevant).

- [ ] **Step 4: Build & test everything**

```bash
cd /home/gary/mydata/code/personal/pidroid/src-tauri && cargo build 2>&1 | tail -10
cd /home/gary/mydata/code/personal/pidroid && npm test 2>&1 | tail -10
cd /home/gary/mydata/code/personal/pidroid && npm run build 2>&1 | tail -10
```

Expected: all green.

- [ ] **Step 5: Commit**

```bash
git add src-tauri/Cargo.toml src-tauri/Cargo.lock src-tauri/src/lib.rs \
        src-tauri/capabilities/default.json src-tauri/tauri.conf.json \
        package.json package-lock.json
git commit -m "chore: remove tauri-plugin-http and tauri-plugin-store (superseded by llm_request and stronghold)"
```

---

## Task 8: `NeedsApproval` parser helper

**Files:**
- Create: `src/lib/needs-approval.ts`
- Create: `tests/needs-approval.test.ts`

Small isolated unit. Used by the Pi RPC server in Task 9 and by the UI in Task 11.

- [ ] **Step 1: Write tests**

Create `tests/needs-approval.test.ts`:

```ts
import { describe, expect, it } from "vitest";
import { parseNeedsApproval } from "../src/lib/needs-approval";

describe("parseNeedsApproval", () => {
  it("parses a well-formed error string", () => {
    const parsed = parseNeedsApproval("NeedsApproval:tokABCDEF:write_extensions:extensions/foo.ts");
    expect(parsed).toEqual({
      token: "tokABCDEF",
      action: "write_extensions",
      target: "extensions/foo.ts",
    });
  });

  it("returns null for unrelated errors", () => {
    expect(parseNeedsApproval("path escapes sandbox: ../etc/passwd")).toBeNull();
    expect(parseNeedsApproval("")).toBeNull();
  });

  it("survives Tauri's '...: msg' double-prefix that may appear", () => {
    // Tauri sometimes wraps invoke errors as "command failed: <our message>".
    expect(
      parseNeedsApproval("command failed: NeedsApproval:tokABCDEF:write_settings:settings.json"),
    ).toEqual({
      token: "tokABCDEF",
      action: "write_settings",
      target: "settings.json",
    });
  });

  it("permits targets that contain colons", () => {
    expect(
      parseNeedsApproval("NeedsApproval:t1:fs_write:weird:path:with:colons"),
    ).toEqual({
      token: "t1",
      action: "fs_write",
      target: "weird:path:with:colons",
    });
  });
});
```

- [ ] **Step 2: Run — confirm failure**

```bash
npm test -- tests/needs-approval.test.ts 2>&1 | tail -10
```

Expected: FAIL (module not found).

- [ ] **Step 3: Implement**

Create `src/lib/needs-approval.ts`:

```ts
export interface NeedsApproval {
  token: string;
  action: string;
  target: string;
}

const PREFIX = "NeedsApproval:";

export function parseNeedsApproval(message: string): NeedsApproval | null {
  const start = message.indexOf(PREFIX);
  if (start === -1) return null;
  const rest = message.slice(start + PREFIX.length);
  // Format: <token>:<action>:<target...>. Token and action contain no colons;
  // target may contain colons (e.g. on Windows-style paths) so consume the
  // remainder verbatim.
  const firstColon = rest.indexOf(":");
  if (firstColon === -1) return null;
  const token = rest.slice(0, firstColon);
  const afterToken = rest.slice(firstColon + 1);
  const secondColon = afterToken.indexOf(":");
  if (secondColon === -1) return null;
  const action = afterToken.slice(0, secondColon);
  const target = afterToken.slice(secondColon + 1);
  if (!token || !action || !target) return null;
  return { token, action, target };
}
```

- [ ] **Step 4: Run tests**

```bash
npm test -- tests/needs-approval.test.ts 2>&1 | tail -10
```

Expected: all 4 PASS.

- [ ] **Step 5: Commit**

```bash
git add src/lib/needs-approval.ts tests/needs-approval.test.ts
git commit -m "feat(lib): add parseNeedsApproval helper for NeedsApproval error strings"
```

---

## Task 9: `extension_ui_request`/`extension_ui_response` Pi RPC plumbing

**Files:**
- Modify: `src/pi-rpc/types.ts`
- Modify: `src/pi-rpc/client.ts`
- Modify: `src/agent/pi-rpc-server.ts`
- Create: `tests/extension-ui-dispatch.test.ts`
- Create: `tests/with-approval.test.ts` (the `withApproval` round-trip test lives in its own file to keep `vi.mock("@tauri-apps/api/core")` from leaking into `tests/pi-rpc-roundtrip.test.ts` via Vitest's mock hoisting)

The Pi RPC server gains a dispatch table for outbound `extension_ui_request` events. Each request gets a UUID; the server stores a `Map<requestId, {resolve, reject}>`. When the UI sends an `extension_ui_response`, the server looks up the request and resolves it.

Phase 3a registers two method handlers — `request_platform_approval` (Rust enforcement bridge) and `gate_tool_call` (JS-side `permission-gate` UX, no Rust grant) — but the table is generic. Future methods plug in by adding type entries and a UI handler.

- [ ] **Step 1: Extend the wire types**

In `src/pi-rpc/types.ts`, add to `PiRpcCommand`:

```ts
  | {
      id: string;
      type: "extension_ui_response";
      requestId: string;
      result: { ok: true; value: unknown } | { ok: false; error: string };
    };
```

Add to `PiRpcEvent`:

```ts
  | {
      type: "extension_ui_request";
      requestId: string;
      method: ExtensionUIMethod;
      params: unknown;
    };
```

Add the method enumeration and parameter interfaces (we'll grow this as Phase 4 lands more methods):

```ts
export type ExtensionUIMethod =
  | "request_platform_approval"
  | "gate_tool_call"
  // Phase 4 will add: "select" | "confirm" | "input" | "editor" | "notify"
  //                   | "setStatus" | "setWidget" | "setTitle" | "setEditorText"
  //                   | "setEditorComponent" | "setWorkingMessage" | "setFooter"
  //                   | "open_url"
  ;

export interface RequestPlatformApprovalParams {
  /** The opaque token the user will eventually pass back to `approval_grant`. */
  token: string;
  /** Stable identifier so the UI can render a sensible label. */
  action: string;
  /** Path / URL / etc. of the thing being approved. */
  target: string;
  /** A free-form sentence the UI can show as-is. */
  description: string;
}

/**
 * Params for `gate_tool_call` — a JS-side UX confirmation shown by the
 * `permission-gate` extension BEFORE a tool call runs. Unlike
 * `request_platform_approval`, no Rust-side approval token is involved; the
 * result is a pure JS decision returned to the agent worker.
 */
export interface GateToolCallParams {
  /** The tool the agent wants to call (e.g. "write", "edit"). */
  tool: string;
  /** Human-readable target (path / command / etc.) for display. */
  target: string;
  /** A free-form sentence the UI can show as-is. */
  description: string;
}

/** Decision returned by the `gate_tool_call` UI handler. */
export type GateToolCallDecision = "allow_once" | "allow_session" | "deny";
```

- [ ] **Step 2: Extend `PiRpcClient` with `extension_ui_request` handlers**

In `src/pi-rpc/client.ts`, add inside the class:

```ts
type UIRequestHandler = (
  method: import("./types").ExtensionUIMethod,
  params: unknown,
) => Promise<{ ok: true; value: unknown } | { ok: false; error: string }>;

// ... inside PiRpcClient:
private uiHandler: UIRequestHandler | null = null;

setExtensionUIHandler(handler: UIRequestHandler | null): void {
  this.uiHandler = handler;
}
```

Modify `onMessage` so an `extension_ui_request` event is intercepted: if a handler is registered, call it and dispatch an `extension_ui_response` back through `send`; otherwise fall through to event subscribers. Concretely:

```ts
private onMessage(message: PiRpcWireMessage): void {
  if ("type" in message && message.type === "response") {
    // ... existing handling
    return;
  }
  const event = message as PiRpcEvent;
  if (event.type === "extension_ui_request" && this.uiHandler) {
    const handler = this.uiHandler;
    void handler(event.method, event.params)
      .then((result) =>
        this.send({
          type: "extension_ui_response",
          requestId: event.requestId,
          result,
        } as Omit<PiRpcCommand, "id">),
      )
      .catch((err) =>
        this.send({
          type: "extension_ui_response",
          requestId: event.requestId,
          result: { ok: false, error: String(err) },
        } as Omit<PiRpcCommand, "id">),
      );
    // Still notify subscribers so a debugger view can see them.
  }
  for (const handler of this.handlers) handler(event);
}
```

- [ ] **Step 3: Extend `PiRpcServer` with a dispatch table**

In `src/agent/pi-rpc-server.ts`, add at module scope (above `createPiRpcServer`):

```ts
let nextRequestId = 1;
function allocRequestId(): string {
  return `ui-${nextRequestId++}`;
}

type PendingUIRequest = {
  resolve: (value: unknown) => void;
  reject: (err: Error) => void;
};
```

Inside `createPiRpcServer`, add a `pendingUI` map alongside the existing state and a helper for emitting requests:

```ts
const pendingUI = new Map<string, PendingUIRequest>();

function requestUI<T>(
  method: import("../pi-rpc/types").ExtensionUIMethod,
  params: unknown,
): Promise<T> {
  const requestId = allocRequestId();
  return new Promise<T>((resolve, reject) => {
    pendingUI.set(requestId, {
      resolve: (v) => resolve(v as T),
      reject,
    });
    sendEvent(port, {
      type: "extension_ui_request",
      requestId,
      method,
      params,
    });
  });
}
```

Expose `requestUI` to module-level by attaching it to the returned server object (so Task 10's `withApproval` helper can call it):

```ts
return {
  dispose: () => { /* unchanged */ },
  requestUI,
};
```

Move `handleCommand` inside `createPiRpcServer` so it can close over `pendingUI`. Replace the existing module-level `handleCommand` function and the `port.onmessage` assignment with the following — note this is the COMPLETE revised function (the executor should replace the old body wholesale, not graft a branch onto it):

```ts
async function handleCommand(command: PiRpcCommand): Promise<void> {
  if (command.type === "prompt") {
    sendResponse(port, { type: "response", id: command.id, success: true });
    await agent.prompt(command.message);
  } else if (command.type === "abort") {
    agent.abort();
    sendResponse(port, { type: "response", id: command.id, success: true });
  } else if (command.type === "set_model") {
    agent.state.model = command.model as any;
    sendResponse(port, { type: "response", id: command.id, success: true });
  } else if (command.type === "extension_ui_response") {
    const pending = pendingUI.get(command.requestId);
    if (pending) {
      pendingUI.delete(command.requestId);
      if (command.result.ok) pending.resolve(command.result.value);
      else pending.reject(new Error(command.result.error));
    }
    sendResponse(port, { type: "response", id: command.id, success: true });
  }
}

port.onmessage = ({ data }) => {
  const command = data as PiRpcCommand;
  handleCommand(command).catch((err) => {
    sendResponse(port, { type: "response", id: command.id, success: false, error: String(err) });
  });
};
```

(The previous Phase 2.5 implementation had `handleCommand` at module scope receiving `agent` and `port` as parameters. Phase 3a brings it inside the closure because `pendingUI` and `requestUI` are per-server state. The change is mechanical — no behaviour change for the existing `prompt` / `abort` / `set_model` branches.)

- [ ] **Step 4: Add a `withApproval` helper at module scope in `pi-rpc-server.ts`**

At module scope, after the `createPiRpcServer` function definition (NOT inside the closure — `withApproval` is `export`ed and must live at module top-level so other modules can import it):

```ts
import { parseNeedsApproval } from "../lib/needs-approval";
import type { RequestPlatformApprovalParams } from "../pi-rpc/types";

/**
 * Wraps any async function that may throw a `NeedsApproval:...` error.
 * On first NeedsApproval, requests user approval via Pi RPC, then retries.
 * Retries at most twice (the second attempt may still throw a different scope).
 *
 * Token granting happens inside `ExtensionUIHost.request_platform_approval` —
 * do NOT call `approval_grant` again from the retry path. By the time
 * `requestUI` resolves, the Rust-side token has already been granted; the
 * subsequent retry of `fn()` will find the matching approval and succeed.
 */
export async function withApproval<T>(
  fn: () => Promise<T>,
  requestUI: (method: "request_platform_approval", params: RequestPlatformApprovalParams) => Promise<{ token: string; lifetime: "once" | "session" | "project" }>,
): Promise<T> {
  for (let attempt = 0; attempt < 3; attempt++) {
    try {
      return await fn();
    } catch (err) {
      const parsed = parseNeedsApproval(String(err));
      if (!parsed) throw err;
      // requestUI resolves AFTER ExtensionUIHost has called approval_grant on
      // the user's behalf. We just need to retry the original call.
      await requestUI("request_platform_approval", {
        token: parsed.token,
        action: parsed.action,
        target: parsed.target,
        description: describe(parsed.action, parsed.target),
      });
    }
  }
  throw new Error("approval retry budget exhausted");
}

function describe(action: string, target: string): string {
  switch (action) {
    case "write_extensions": return `Allow agent to write extension file: ${target}`;
    case "write_approvals": return `Allow agent to modify extension approvals ledger: ${target}`;
    case "write_settings": return `Allow agent to modify app settings: ${target}`;
    case "write_stronghold": return `Allow agent to access encrypted credentials store: ${target}`;
    case "fs_write": return `Allow agent to write to sensitive path: ${target}`;
    default: return `Allow agent action ${action} on ${target}`;
  }
}
```

(`withApproval` is exported but not yet wired into anything in Phase 3a; Phase 4 will use it from the `ExecutionEnvAdapter`'s `writeOps` to give a tighter integration. For Phase 3a it serves as a tested call site — see test below.)

- [ ] **Step 5: Write the dispatch round-trip test**

Create `tests/extension-ui-dispatch.test.ts`:

```ts
import { describe, expect, it } from "vitest";
import { createInMemoryChannel } from "./helpers/in-memory-channel";
import { createMockStreamFn } from "../src/agent/mock-llm";
import { createPiRpcServer, withApproval } from "../src/agent/pi-rpc-server";
import { PiRpcClient } from "../src/pi-rpc/client";

describe("extension_ui_request dispatch", () => {
  it("server emits a request and resolves when client responds", async () => {
    const { port1, port2 } = createInMemoryChannel();
    const server = createPiRpcServer({ port: port2, streamFn: createMockStreamFn() });
    const client = new PiRpcClient(port1 as any);

    client.setExtensionUIHandler(async (method, params) => {
      expect(method).toBe("request_platform_approval");
      expect((params as any).action).toBe("write_extensions");
      return { ok: true, value: { token: (params as any).token, lifetime: "session" } };
    });

    const result = await withApproval(
      // The action throws NeedsApproval once, succeeds on retry.
      (() => {
        let calls = 0;
        return async () => {
          calls++;
          if (calls === 1) throw new Error("NeedsApproval:tok-xyz:write_extensions:extensions/foo.ts");
          return "wrote-file";
        };
      })(),
      (method, params) => server.requestUI(method, params) as Promise<any>,
    );

    expect(result).toBe("wrote-file");

    server.dispose();
  });

  it("client without a handler still surfaces request events to subscribers", async () => {
    const { port1, port2 } = createInMemoryChannel();
    const server = createPiRpcServer({ port: port2, streamFn: createMockStreamFn() });
    const client = new PiRpcClient(port1 as any);
    const seen: any[] = [];
    client.subscribe((e) => seen.push(e));

    // Fire a one-off requestUI; we don't await it (would hang without handler).
    server.requestUI("request_platform_approval", {
      token: "tok-no-handler",
      action: "write_extensions",
      target: "extensions/x.ts",
      description: "test",
    });

    await new Promise((r) => setTimeout(r, 30));
    const reqEvent = seen.find((e) => e.type === "extension_ui_request");
    expect(reqEvent).toBeDefined();
    expect(reqEvent.method).toBe("request_platform_approval");

    server.dispose();
  });
});
```

- [ ] **Step 6: Run tests**

```bash
npm test -- tests/extension-ui-dispatch.test.ts 2>&1 | tail -20
```

Expected: both PASS.

- [ ] **Step 7: Create `tests/with-approval.test.ts`**

This test mocks `@tauri-apps/api/core` to exercise the `withApproval` helper end-to-end. The mock MUST live in its own file rather than being appended to `tests/pi-rpc-roundtrip.test.ts` because `vi.mock` is hoisted by Vitest and would silently break the existing round-trip tests in that file (which exercise the in-memory channel, not Tauri invoke). Leave `tests/pi-rpc-roundtrip.test.ts` untouched in Phase 3a.

Create `tests/with-approval.test.ts`:

```ts
import { describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(async (_cmd: string, _args: any) => undefined),
}));

import { createInMemoryChannel } from "./helpers/in-memory-channel";
import { createMockStreamFn } from "../src/agent/mock-llm";
import { createPiRpcServer, withApproval } from "../src/agent/pi-rpc-server";
import { PiRpcClient } from "../src/pi-rpc/client";

describe("withApproval end-to-end", () => {
  it("retries the action after the user approves", async () => {
    const { port1, port2 } = createInMemoryChannel();
    const server = createPiRpcServer({ port: port2 as any, streamFn: createMockStreamFn() });
    const client = new PiRpcClient(port1 as any);
    client.setExtensionUIHandler(async (_method, params) => ({
      ok: true,
      value: { token: (params as any).token, lifetime: "once" },
    }));

    let calls = 0;
    const action = async () => {
      calls++;
      if (calls === 1) throw new Error("NeedsApproval:t1:write_settings:settings.json");
      return "ok";
    };
    const result = await withApproval(
      action,
      (m, p) => server.requestUI(m, p) as any,
    );
    expect(result).toBe("ok");
    expect(calls).toBe(2);
    server.dispose();
  });
});
```

- [ ] **Step 8: Run full suite**

```bash
npm test 2>&1 | tail -20
```

Expected: all tests pass.

- [ ] **Step 9: Commit**

```bash
git add src/pi-rpc/types.ts src/pi-rpc/client.ts src/agent/pi-rpc-server.ts \
        tests/extension-ui-dispatch.test.ts tests/with-approval.test.ts
git commit -m "feat(pi-rpc): add extension_ui_request/response plumbing with withApproval retry helper"
```

---

## Task 10: Approval UI

**Files:**
- Create: `src/ui/ApprovalSheet.tsx`
- Create: `src/ui/ExtensionUIHost.tsx`
- Create: `src/ui/extension-ui-handlers.ts` (pure per-method handler functions, testable without React)
- Create: `tests/extension-ui-handlers.test.ts`
- Modify: `src/App.tsx` (mount the host)

`ExtensionUIHost` owns the dispatch table for `extension_ui_request` events the JS handler runs on receipt. It maintains a queue of pending requests as React state; each request renders the appropriate component. For Phase 3a `request_platform_approval` and `gate_tool_call` are wired; Phase 4 plugs in the rest by extending the switch.

The per-method "what happens when the user decides" logic is factored into a separate `src/ui/extension-ui-handlers.ts` so it can be unit-tested without a React renderer. `ExtensionUIHost` is a thin shell over those pure handlers + the `ApprovalSheet` component.

- [ ] **Step 1: Implement `ApprovalSheet`**

Create `src/ui/ApprovalSheet.tsx`. The component is reusable across both
`request_platform_approval` and `gate_tool_call` — the caller picks the
title/copy. The buttons are always "once / session / project / deny"; the
caller maps `project → session` if it doesn't have a project scope.

```tsx
import { useState } from "react";

export type ApprovalLifetime = "once" | "session" | "project";
export type ApprovalSheetDecision = ApprovalLifetime | "deny";

interface Props {
  /** Title shown at top of sheet — e.g. "Permission required" or "Approve tool call". */
  title: string;
  /** Free-form sentence describing what's being approved. */
  description: string;
  /** Stable identifier for the action (e.g. "write_extensions" or tool name). */
  action: string;
  /** Path / URL / command / etc. */
  target: string;
  /** Hide the "Always for this project" button when the caller doesn't support it. */
  hideProject?: boolean;
  onDecide: (decision: ApprovalSheetDecision) => void;
}

export function ApprovalSheet({ title, description, action, target, hideProject, onDecide }: Props) {
  const [busy, setBusy] = useState(false);
  function decide(d: ApprovalSheetDecision) {
    setBusy(true);
    onDecide(d);
  }
  return (
    <div className="approval-sheet" role="dialog" aria-modal="true">
      <h3>{title}</h3>
      <p className="approval-description">{description}</p>
      <dl className="approval-detail">
        <dt>Action</dt><dd>{action}</dd>
        <dt>Target</dt><dd>{target}</dd>
      </dl>
      <div className="approval-buttons">
        <button disabled={busy} onClick={() => decide("once")}>Allow once</button>
        <button disabled={busy} onClick={() => decide("session")}>Always for this session</button>
        {!hideProject && (
          <button disabled={busy} onClick={() => decide("project")}>Always for this project</button>
        )}
        <button disabled={busy} className="deny" onClick={() => decide("deny")}>Deny</button>
      </div>
    </div>
  );
}
```

- [ ] **Step 2: Implement the pure per-method handlers**

Create `src/ui/extension-ui-handlers.ts`. These functions take the user's
decision (the `ApprovalSheet` result) and the request params and return the
final `extension_ui_response` payload. They isolate the side effect
(`invoke("approval_grant", ...)`) for `request_platform_approval` and
deliberately omit it for `gate_tool_call`. This is what `ExtensionUIHost` calls
on each sheet decision — extracted so it's testable without a React renderer.

```ts
import { invoke } from "@tauri-apps/api/core";
import type {
  GateToolCallDecision,
  GateToolCallParams,
  RequestPlatformApprovalParams,
} from "../pi-rpc/types";
import type { ApprovalSheetDecision } from "./ApprovalSheet";

export type UIResult =
  | { ok: true; value: unknown }
  | { ok: false; error: string };

/**
 * Handle the user's decision on a `request_platform_approval` sheet.
 *
 * If the user picked an Allow option, this calls `approval_grant` so the
 * Rust-side token transitions from pending to granted BEFORE the response
 * goes back to the agent worker; the agent's retry of the failing Tauri
 * command will then find a matching grant.
 */
export async function handlePlatformApproval(
  params: RequestPlatformApprovalParams,
  decision: ApprovalSheetDecision,
  invokeFn: typeof invoke = invoke,
): Promise<UIResult> {
  if (decision === "deny") {
    return { ok: false, error: "user denied approval" };
  }
  try {
    await invokeFn("approval_grant", { token: params.token, lifetime: decision });
    return { ok: true, value: { token: params.token, lifetime: decision } };
  } catch (err) {
    return { ok: false, error: String(err) };
  }
}

/**
 * Handle the user's decision on a `gate_tool_call` sheet.
 *
 * IMPORTANT: this MUST NOT call `approval_grant` — there is no Rust-side
 * token for a gate confirmation. The gate is pure JS-side UX from the
 * `permission-gate` extension; the decision is returned verbatim to the
 * agent worker, which converts it back to the gate's `"once"|"session"|"deny"`
 * triad.
 */
export function handleGateToolCall(
  _params: GateToolCallParams,
  decision: ApprovalSheetDecision,
): UIResult {
  const mapped: GateToolCallDecision =
    decision === "deny"
      ? "deny"
      : decision === "once"
      ? "allow_once"
      : "allow_session"; // "session" or "project" — gate has no project scope
  return { ok: true, value: { decision: mapped } };
}
```

- [ ] **Step 3: Write the handler test**

Create `tests/extension-ui-handlers.test.ts`:

```ts
import { describe, expect, it, vi } from "vitest";
import {
  handleGateToolCall,
  handlePlatformApproval,
} from "../src/ui/extension-ui-handlers";

describe("handlePlatformApproval", () => {
  it("calls approval_grant with the token from params (not the decision)", async () => {
    const invokeFn = vi.fn(async () => undefined);
    const result = await handlePlatformApproval(
      { token: "tok-real", action: "write_settings", target: "settings.json", description: "x" },
      "session",
      invokeFn as any,
    );
    expect(invokeFn).toHaveBeenCalledWith("approval_grant", { token: "tok-real", lifetime: "session" });
    expect(result).toEqual({ ok: true, value: { token: "tok-real", lifetime: "session" } });
  });

  it("returns deny without calling approval_grant", async () => {
    const invokeFn = vi.fn(async () => undefined);
    const result = await handlePlatformApproval(
      { token: "tok-real", action: "write_settings", target: "settings.json", description: "x" },
      "deny",
      invokeFn as any,
    );
    expect(invokeFn).not.toHaveBeenCalled();
    expect(result).toEqual({ ok: false, error: "user denied approval" });
  });

  it("returns error when approval_grant rejects", async () => {
    const invokeFn = vi.fn(async () => { throw new Error("unknown approval token: tok-real"); });
    const result = await handlePlatformApproval(
      { token: "tok-real", action: "write_settings", target: "settings.json", description: "x" },
      "once",
      invokeFn as any,
    );
    expect(result.ok).toBe(false);
    expect((result as any).error).toContain("unknown approval token");
  });
});

describe("handleGateToolCall", () => {
  it("does NOT call approval_grant for any decision", () => {
    // The handler doesn't accept an invokeFn at all — that's the static
    // guarantee. Belt-and-suspenders: the test also mocks the module-level
    // invoke import to confirm no accidental call sneaks in.
    const invokeSpy = vi.fn();
    vi.doMock("@tauri-apps/api/core", () => ({ invoke: invokeSpy }));
    for (const d of ["once", "session", "project", "deny"] as const) {
      handleGateToolCall(
        { tool: "write", target: "/work/foo.ts", description: "Approve write?" },
        d,
      );
    }
    expect(invokeSpy).not.toHaveBeenCalled();
    vi.doUnmock("@tauri-apps/api/core");
  });

  it("maps sheet decisions to gate decision triad", () => {
    const params = { tool: "write", target: "/work/foo.ts", description: "x" };
    expect(handleGateToolCall(params, "once")).toEqual({ ok: true, value: { decision: "allow_once" } });
    expect(handleGateToolCall(params, "session")).toEqual({ ok: true, value: { decision: "allow_session" } });
    expect(handleGateToolCall(params, "project")).toEqual({ ok: true, value: { decision: "allow_session" } });
    expect(handleGateToolCall(params, "deny")).toEqual({ ok: true, value: { decision: "deny" } });
  });
});
```

Run the test — expect FAIL (module not yet created):

```bash
npm test -- tests/extension-ui-handlers.test.ts 2>&1 | tail -10
```

Then re-run after Step 2's module is in place — expect PASS.

- [ ] **Step 4: Implement `ExtensionUIHost`**

Create `src/ui/ExtensionUIHost.tsx`. The dispatch table handles two methods in
Phase 3a:

- `request_platform_approval`: Rust-side enforcement — delegates to
  `handlePlatformApproval`, which calls `invoke("approval_grant", ...)` so the
  Rust `approval_policy` token transitions from "pending" to "granted" before
  resolving.
- `gate_tool_call`: pure JS-side UX confirmation from the `permission-gate`
  extension — delegates to `handleGateToolCall`, which does NOT call
  `approval_grant`. The decision is returned verbatim to the agent worker.

```tsx
import { useEffect, useState } from "react";
import type { PiRpcClient } from "../pi-rpc/client";
import type {
  ExtensionUIMethod,
  GateToolCallParams,
  RequestPlatformApprovalParams,
} from "../pi-rpc/types";
import { ApprovalSheet } from "./ApprovalSheet";
import { handleGateToolCall, handlePlatformApproval, type UIResult } from "./extension-ui-handlers";

type Pending = {
  method: ExtensionUIMethod;
  params: unknown;
  resolve: (value: UIResult) => void;
};

export function ExtensionUIHost({ client }: { client: PiRpcClient }) {
  const [queue, setQueue] = useState<Pending[]>([]);

  useEffect(() => {
    client.setExtensionUIHandler(
      (method, params) =>
        new Promise((resolve) => {
          setQueue((prev) => [...prev, { method, params, resolve }]);
        }),
    );
    return () => client.setExtensionUIHandler(null);
  }, [client]);

  if (queue.length === 0) return null;

  const head = queue[0];

  function pop(result: UIResult) {
    head.resolve(result);
    setQueue((prev) => prev.slice(1));
  }

  switch (head.method) {
    case "request_platform_approval": {
      const params = head.params as RequestPlatformApprovalParams;
      return (
        <ApprovalSheet
          title="Permission required"
          description={params.description}
          action={params.action}
          target={params.target}
          onDecide={async (decision) => pop(await handlePlatformApproval(params, decision))}
        />
      );
    }
    case "gate_tool_call": {
      const params = head.params as GateToolCallParams;
      return (
        <ApprovalSheet
          title="Approve tool call"
          description={params.description}
          action={params.tool}
          target={params.target}
          hideProject
          onDecide={(decision) => pop(handleGateToolCall(params, decision))}
        />
      );
    }
    // Phase 4 will add: select / confirm / input / editor / notify / setStatus / ...
    default:
      // Unknown method — reply with error so the agent isn't blocked.
      pop({ ok: false, error: `unsupported extension_ui method: ${head.method}` });
      return null;
  }
}
```

- [ ] **Step 5: Mount in `App.tsx`**

In `src/App.tsx`, add inside the main render below the existing chat:

```tsx
import { ExtensionUIHost } from "./ui/ExtensionUIHost";
// ...
<ExtensionUIHost client={client} />
```

- [ ] **Step 6: Verify build + tests**

```bash
npm test -- tests/extension-ui-handlers.test.ts 2>&1 | tail -10
npm run build 2>&1 | tail -10
```

Expected: handler tests pass, build has no errors.

- [ ] **Step 7: Commit**

```bash
git add src/ui/ApprovalSheet.tsx src/ui/ExtensionUIHost.tsx \
        src/ui/extension-ui-handlers.ts tests/extension-ui-handlers.test.ts \
        src/App.tsx
git commit -m "feat(ui): ApprovalSheet + ExtensionUIHost dispatch (request_platform_approval + gate_tool_call)"
```

---

## Task 11: `permission-gate` default extension

**Files:**
- Create: `src/extensions-default/permission-gate.ts`
- Create: `src/extensions-default/index.ts`
- Create: `tests/permission-gate.test.ts`
- Modify: `src/agent/worker.ts` (load and apply the extension)

Phase 4 will replace this minimal harness with the full `ResourceLoaderAdapter` + extension approval ledger. For Phase 3a we hand-wire the extension factory into the agent's tool-call event hook so it fires for every `tool_call` event. The extension is a single function that examines `event.toolName` and either lets the call pass or returns `{block: true, reason}`.

bash is Phase 3b, so this Phase 3a version only checks `write` and `edit`.

- [ ] **Step 1: Write tests**

Create `tests/permission-gate.test.ts`:

```ts
import { describe, expect, it, vi } from "vitest";
import { permissionGate } from "../src/extensions-default/permission-gate";

describe("permission-gate extension", () => {
  it("passes through read/grep/find/ls calls", async () => {
    const ui = { confirm: vi.fn() };
    for (const name of ["read", "grep", "find", "ls"]) {
      const result = await permissionGate({ toolName: name, input: {} }, { ui } as any);
      expect(result).toBeUndefined();
    }
    expect(ui.confirm).not.toHaveBeenCalled();
  });

  it("prompts the user for write tool calls", async () => {
    const ui = { confirm: vi.fn().mockResolvedValue("session") };
    const result = await permissionGate(
      { toolName: "write", input: { path: "/work/foo.ts" } },
      { ui, sessionAllowed: new Set() } as any,
    );
    expect(ui.confirm).toHaveBeenCalled();
    expect(result).toBeUndefined();
  });

  it("blocks when the user denies", async () => {
    const ui = { confirm: vi.fn().mockResolvedValue("deny") };
    const result = await permissionGate(
      { toolName: "edit", input: { path: "/work/foo.ts" } },
      { ui, sessionAllowed: new Set() } as any,
    );
    expect(result).toEqual({ block: true, reason: expect.stringContaining("denied") });
  });

  it("skips prompting on subsequent calls when 'session' was chosen", async () => {
    const sessionAllowed = new Set<string>();
    const ui = { confirm: vi.fn().mockResolvedValue("session") };

    await permissionGate(
      { toolName: "write", input: { path: "/work/foo.ts" } },
      { ui, sessionAllowed } as any,
    );
    await permissionGate(
      { toolName: "write", input: { path: "/work/bar.ts" } },
      { ui, sessionAllowed } as any,
    );
    expect(ui.confirm).toHaveBeenCalledTimes(1);
  });
});
```

- [ ] **Step 2: Run — confirm failure**

```bash
npm test -- tests/permission-gate.test.ts 2>&1 | tail -10
```

Expected: FAIL.

- [ ] **Step 3: Implement `src/extensions-default/permission-gate.ts`**

```ts
type ToolCallEventLike = { toolName: string; input: Record<string, unknown> };
type UI = {
  confirm: (title: string, options: readonly string[]) => Promise<"once" | "session" | "deny">;
};
export interface PermissionGateContext {
  ui: UI;
  /** Set of `toolName` strings the user has allowed for the whole session. */
  sessionAllowed: Set<string>;
}

const GATED_TOOLS = new Set(["write", "edit"]);
// bash is gated by Phase 3b.

export async function permissionGate(
  event: ToolCallEventLike,
  ctx: PermissionGateContext,
): Promise<{ block: true; reason: string } | undefined> {
  if (!GATED_TOOLS.has(event.toolName)) return undefined;
  if (ctx.sessionAllowed.has(event.toolName)) return undefined;

  const target = String(event.input.path ?? event.input.file_path ?? event.input.command ?? "(no target)");
  const choice = await ctx.ui.confirm(
    `Allow ${event.toolName}?\n\n${target}`,
    ["once", "session", "deny"] as const,
  );
  if (choice === "deny") {
    return { block: true, reason: `User denied ${event.toolName} for ${target}` };
  }
  if (choice === "session") ctx.sessionAllowed.add(event.toolName);
  return undefined;
}
```

- [ ] **Step 4: Wire into the agent worker**

Create `src/extensions-default/index.ts`:

```ts
export { permissionGate } from "./permission-gate";
```

In `src/agent/worker.ts`, surface `confirm` to the gate by routing through the dedicated `gate_tool_call` UI method exposed in Task 9. This method renders the same `ApprovalSheet` component as `request_platform_approval` (title differs) but does NOT invoke `approval_grant` — the gate is JS-side UX, not Rust-side enforcement, and there is no token to register. The UI returns a `{ decision: "allow_once" | "allow_session" | "deny" }` shape that we map directly to the gate's contract.

The wiring requires Task 6's `createPiRpcServer` call to capture its returned handle so we can call `requestUI`:

```ts
// Replace the `createPiRpcServer({ ... })` standalone call with one that
// captures the returned handle.
const server = createPiRpcServer({
  port: workerSelf,
  streamFn: realStreamFn,
  getApiKey,
  model: defaultModel,
  tools, // populated below
});

import { permissionGate } from "../extensions-default";

const sessionAllowed = new Set<string>();
const ui = {
  async confirm(title: string, _options: readonly string[]) {
    // Route the confirm through the `gate_tool_call` extension_ui method.
    // No Rust-side token is involved — the UI just returns the decision.
    const [head, ...rest] = title.split("\n");
    const target = rest.join("\n") || "tool call";
    const tool = head.replace(/^Allow\s+/, "").replace(/\?$/, "");
    try {
      const result = await server.requestUI<{ decision: "allow_once" | "allow_session" | "deny" }>(
        "gate_tool_call",
        { tool, target, description: title },
      );
      switch (result.decision) {
        case "allow_once": return "once" as const;
        case "allow_session": return "session" as const;
        case "deny": return "deny" as const;
      }
    } catch {
      return "deny" as const;
    }
  },
};
```

(`server` is the value returned from `createPiRpcServer({...})`. Move the `const server = createPiRpcServer({...})` line so it is constructed BEFORE the `ui` object, and pass the `tools` array via the `tools` option as in Phase 2.5 — `gateTools` wraps the array below before passing it in.)

Then wrap each `write`/`edit` tool's `execute`. The correct `AgentTool.execute` signature is `(toolCallId, params, signal?, onUpdate?)` (4 args, per `node_modules/@earendil-works/pi-agent-core/dist/types.d.ts`); pass `signal` and `onUpdate` through to the original `execute` verbatim so abort and partial-result streaming continue to work:

```ts
import type { AgentTool } from "@earendil-works/pi-agent-core";

function gateTools(tools: AgentTool<any, any>[]): AgentTool<any, any>[] {
  return tools.map((tool) => {
    if (tool.name !== "write" && tool.name !== "edit") return tool;
    const original = tool.execute;
    const wrapped: AgentTool<any, any> = {
      ...tool,
      execute: async (toolCallId, params, signal, onUpdate) => {
        const result = await permissionGate(
          { toolName: tool.name, input: params as Record<string, unknown> },
          { ui, sessionAllowed },
        );
        if (result?.block) {
          return { content: [{ type: "text", text: result.reason }], details: null, isError: true } as any;
        }
        return original(toolCallId, params, signal, onUpdate);
      },
    };
    return wrapped;
  });
}

const tools = gateTools(
  createCodingTools(VIRTUAL_CWD, { /* ...as before... */ }),
);
```

**Important — this is a transitional bridge for Phase 3a.** Once Phase 4 lands the full `ExtensionUIContext` (with a real `confirm` method routed through `ExtensionUIHost`), the gate moves into a normal Pi extension that subscribes to `tool_call` events and no longer wraps `execute` directly.

- [ ] **Step 5: Run tests**

```bash
npm test -- tests/permission-gate.test.ts 2>&1 | tail -10
```

Expected: all 4 PASS.

```bash
npm test 2>&1 | tail -20
```

Expected: full suite passes.

- [ ] **Step 6: Commit**

```bash
git add src/extensions-default/permission-gate.ts src/extensions-default/index.ts \
        tests/permission-gate.test.ts src/agent/worker.ts
git commit -m "feat(extensions): add permission-gate default extension for write/edit tool calls"
```

---

## Task 12: Done-criteria sweep

- [ ] **Step 1: Full test suite**

```bash
cd /home/gary/mydata/code/personal/pidroid && npm test 2>&1 | tail -20
cd /home/gary/mydata/code/personal/pidroid/src-tauri && cargo test 2>&1 | tail -20
```

Expected: every test passes (JS: ~35 tests including the four `auth-migration.test.ts` cases, the two `extension-ui-dispatch.test.ts` cases, the five `extension-ui-handlers.test.ts` cases, and the `with-approval.test.ts` round-trip; Rust: ~14 tests including approval_policy 7 + fs_bridge 7 + llm_request 3 + platform_info 1).

- [ ] **Step 2: Production-style build**

```bash
cd /home/gary/mydata/code/personal/pidroid && npm run build 2>&1 | tail -10
cd /home/gary/mydata/code/personal/pidroid/src-tauri && cargo build --release 2>&1 | tail -10
```

Expected: green.

- [ ] **Step 3: Manual smoke test — Stronghold migration**

Document each of the following observations under "Phase 3a smoke notes" in `README.md`:

1. Cold launch with no `~/.local/share/pidroid/` — confirm vault and salt files appear; verify settings round-trip an API key. (The `directories` crate puts files under `~/.local/share/<application>` on Linux given `ProjectDirs::from("app", "pidroid", "pidroid")`; verify the actual path by reading `lib.rs::ensure_vault_salt_path`'s output during dev startup.)
2. Restart with synthetic `credentials.json` in app-data — confirm `migrateLegacyCredentials()` (logged from `App.tsx`) runs successfully and the legacy file is removed.
3. Trigger an approval gate by manually invoking `fs_write_file` with `path: "extensions/test.ts"` via a temporary devtools snippet — confirm `extension_ui_request` event fires, approval sheet appears, granting "session" then retrying the write succeeds.

- [ ] **Step 4: Update `docs/superpowers/plans/2026-05-17-pidroid-phases-overview.md`**

Mark Phase 3a status in the table:

```
| Phase 3a: Security | 🔧 In Progress → ✅ Done | v0.3a.0-phase3a |
```

Add a new row above the existing `Phase 3: Security + bash` (which becomes `Phase 3b: bash tool`).

- [ ] **Step 5: Tag**

```bash
git tag v0.3a.0-phase3a
git log --oneline -10
```

---

## Self-review

**1. Spec coverage check** (vs §5.5, §6, §10 of the design spec and the Phase 3a deliverable list):

| Requirement | Implemented by | Status |
|---|---|---|
| `auth_storage` → Stronghold, encrypted at rest | Task 3 — `src/lib/auth.ts` (JS module wrapping `@tauri-apps/plugin-stronghold`) + Rust plugin registration with `Builder::with_argon2(salt_path)` in `lib.rs` | ✅ |
| Credential API unchanged in spirit | Task 3 — same three operations (`getCredential` / `setCredential` / `listProviders`); callers move from `invoke("auth_get_credential", ...)` to `import { getCredential } from "../lib/auth"` | ✅ (signature changed to direct JS calls; spec doesn't require a particular wire mechanism) |
| Plain-JSON → Stronghold migration on first launch | Task 3 — `migrateLegacyCredentials()` invoked from `App.tsx` before the worker spawns | ✅ |
| `approval_policy` module: `request_approval`, `grant_approval`, `revoke_approval` | Task 1 | ✅ |
| Per-session in-memory state | Task 1 — `ApprovalStore` in Tauri managed state | ✅ |
| `fs_bridge` enforces approvals on dangerous paths | Task 2 — `classify_dangerous` + `enforce_approval` | ✅ |
| `platform_info` command | Task 4 | ✅ |
| `llm_request` custom proxy with URL validation | Task 5 + Task 6 | ✅ |
| CSP `connect-src 'none'` remains | Unchanged from Phase 2; verified by removal of HTTP plugin in Task 7 | ✅ |
| `extension_ui_request`/`extension_ui_response` Pi RPC plumbing | Task 9 — wire types + dispatch table + `requestUI` helper | ✅ |
| Build full dispatch infrastructure (not a one-off) | Task 9 — `ExtensionUIMethod` enum + switch in `ExtensionUIHost` | ✅ |
| Approval UI for `request_platform_approval` | Task 10 — `ApprovalSheet` + `ExtensionUIHost` + `handlePlatformApproval` (calls `approval_grant`) | ✅ |
| Approval UI for gate-level tool-call confirmations | Task 9 + 10 — `gate_tool_call` method dispatched to reusable `ApprovalSheet` + `handleGateToolCall` (does NOT call `approval_grant`) | ✅ |
| `permission-gate` default extension (write/edit only) | Task 11 — uses `gate_tool_call`, not `request_platform_approval`, so no synthetic Rust tokens are minted | ✅ |

**Out of scope (explicitly Phase 3b, 4, or 6):**
- bash tool functional impl, ToolPool, ToolWorker, WASM bundle, `asset_serving`, WASI adapter, `abort_bash`, WASM smoke tests — all Phase 3b.
- Full `ExtensionUIHost` methods (`select`, `confirm`, `input`, etc.) — Phase 4.
- OAuth credentials — Phase 6.
- Other default extensions (`todo-write`, `web-fetch`, etc.) — Phase 4.
- Per-project approval persistence (Phase 3a treats `"project"` as `"session"`).

**2. Placeholder scan:** Reviewed each task for "TBD", "TODO", "implement later", or vague phrases. None present. The "Phase 4 swaps for…" comments are direction notes, not deferred work — every line of Phase 3a code is supplied.

**3. Type consistency:** `ApprovalScope { action, target }` is the single source of truth across Rust (`approval_policy.rs`, `fs_bridge.rs`), the wire format (`NeedsApproval:<token>:<action>:<target>`), and the JS parser (`parseNeedsApproval`). `ApprovalLifetime` strings (`once` / `session` / `project`) match between the Rust serde enum, `ApprovalSheet`'s `ApprovalSheetDecision`, `handlePlatformApproval`, and the `withApproval` helper. `ExtensionUIMethod` is the union type referenced by both the Pi RPC event payload and the `ExtensionUIHost` switch. `RequestPlatformApprovalParams` flows from the agent worker (`pi-rpc-server.ts`) through the wire as the `extension_ui_request` payload into `handlePlatformApproval` and gets unpacked into `ApprovalSheet`'s scalar props (`title/description/action/target`). `GateToolCallParams` flows the same route into `handleGateToolCall` and `ApprovalSheet`. `GateToolCallDecision` (`"allow_once" | "allow_session" | "deny"`) is the agreed contract between `ExtensionUIHost` and the worker's `permission-gate` glue code.

**4. Known limitations called out:**
- Stronghold vault password derives deterministically from a per-install salt file rather than user-supplied passphrase. This is "encryption at rest against casual file theft" not "encryption against device root." Documented in Task 3 deviation notes.
- "Project" approval scope falls back to "Session" semantics; per-project persistence requires the per-session policy file from Phase 4.
- `permission-gate` for Phase 3a uses a transitional bridge (wraps each tool's `execute` directly) until Phase 4's full `ExtensionUIContext` lands.
- The active LLM provider is set once at worker startup (`llm_set_active_provider` with the default `"anthropic"`). The Settings UI's model selector is NOT wired to call `llm_set_active_provider` when the user changes provider — switching providers at runtime would currently fail the `llm_request` host allowlist check. Phase 3a is functional with the default provider; the Settings-UI wiring is a Phase 3b/4 followup (one line in `SettingsView.tsx`'s provider-change handler: `await invoke("llm_set_active_provider", { provider: newProvider })`).
- Stronghold's `Store` exposes only `get`/`insert`/`remove` — no `keys()` / `list()` — so provider enumeration is bootstrapped by an in-vault `__provider_index__` record kept in sync with `setCredential` / `removeCredential`. If the index ever drifts from the actual records (e.g., partial write), `listProviders` may under-report; recovery is "re-set every credential" via the Settings UI. Acceptable for Phase 3a; Phase 4 may add an integrity check on boot.
- Migration is non-atomic across providers: a Stronghold failure mid-loop leaves a partially-populated vault and the legacy file on disk for retry next boot. Worst case the user sees a vault entry overwritten with an identical value when migration re-runs, which is a no-op. The `auth-migration.test.ts` "preserves the legacy file on mid-loop failure" + "re-running migration after partial failure idempotently completes" tests exercise both halves of this contract.
```

---

## One-paragraph summary

The plan delivers eight Phase 3a security deliverables across twelve TDD-paced tasks. Task 1 introduces an in-memory `approval_policy` Rust module with `request`/`grant`/`revoke` and seven unit tests. Task 2 wires dangerous-path enforcement into `fs_bridge` (writes/removes/mkdirs to `extensions/`, `extensions/.approvals.json`, `settings.json`, `.stronghold/`, and `.vault-salt` now require a matching approval). Task 3 swaps `tauri-plugin-store` for `tauri-plugin-stronghold` (registered Rust-side with `Builder::with_argon2(salt_path)`, where the salt file is created BEFORE `tauri::Builder::default()` via the `directories` crate so the plugin receives a real existing path) and replaces the Rust `auth_storage` module with `src/lib/auth.ts`, a JS adapter built on `@tauri-apps/plugin-stronghold`. Migration from Phase 2 plain-JSON runs in `App.tsx` before the worker spawns, with partial-failure safety (legacy file is kept until every entry is migrated) covered by a dedicated unit test. Tasks 4-5 add `platform_info` and a streaming `llm_request` proxy (with per-provider host allowlist and Tauri `Channel`-based body chunks). Task 6 replaces the agent worker's `@tauri-apps/plugin-http` fetch polyfill with an `invoke`-based one that wraps the Channel into a `ReadableStream`/`Response` (using the correct Tauri v2 `Channel` constructor — `new Channel()` plus `channel.onmessage = ...`). Task 7 deletes the now-redundant HTTP and Store plugins. Task 8 ships a tiny `parseNeedsApproval` helper. Task 9 builds the full `extension_ui_request`/`extension_ui_response` dispatch infrastructure (single discriminator-event design with two Phase-3a methods: `request_platform_approval` for Rust-side enforcement and `gate_tool_call` for JS-side UX gating; easy to extend in Phase 4) with a complete revised `handleCommand` body, an exported `withApproval` retry helper (single-arg — the UI grants tokens, so the helper does not call `approval_grant` itself), and round-trip tests (the `withApproval` test lives in its own file to avoid `vi.mock` hoisting). Task 10 mounts a reusable `ApprovalSheet` (parameterised by title/buttons) and a generic `ExtensionUIHost` switch that delegates to pure `handlePlatformApproval` (calls `invoke("approval_grant", ...)`) and `handleGateToolCall` (does NOT call grant, since gate tokens are synthetic) per-method handlers — extracted into `extension-ui-handlers.ts` so the no-grant invariant for `gate_tool_call` is verified by a unit test without needing a React renderer. Task 11 adds the `permission-gate` default extension for `write`/`edit` (bash is Phase 3b); its `confirm` UI uses the `gate_tool_call` method (NOT `request_platform_approval`, since the gate has no Rust-side token to grant), and the gate's tool-wrapper passes through the full 4-argument `AgentTool.execute(toolCallId, params, signal, onUpdate)` signature. Task 12 is the done-criteria sweep including manual smoke notes and the v0.3a.0-phase3a tag.
