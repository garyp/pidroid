# Anthropic Subscription OAuth (Claude Pro/Max) via ModelRuntime.login

**Date:** 2026-07-21
**Status:** Draft (brainstorming complete; awaiting spec review)
**Scope:** Add Anthropic (Claude Pro/Max) OAuth login through Pi 0.80.10's provider-owned auth (`ModelRuntime.login` + `AuthInteraction`), storing the credential in the `CredentialStore` so `ModelRuntime.getAuth()` resolves the bearer and auto-refreshes it — retiring PiDroid's `llm-fetch` header-injection shim **for Anthropic**. Google OAuth is explicitly **out of scope** (see §8). **Depends on the Pi 0.80.10 migration (PR #56) merging first** — this builds on `ModelRuntime` + `StrongholdCredentialStore`.

## 1. Motivation & current state

PiDroid has two parallel, non-interacting auth systems (documented in `src/lib/auth.ts` and `src/agent/stronghold-auth-storage.ts`):
- **API keys** → `CredentialStore` (`set_provider_api_key` → `credentialStore.modify`), which `ModelRuntime.getAuth()` reads. **This works.**
- **OAuth** (`src/oauth/*`) → a separate Stronghold key space (`oauth.<provider>.*`), with the worker's `llm-fetch.ts` monkeypatching `Authorization: Bearer` at request time via `activeProviderId` + `ensureFreshToken`. This **bypasses** `ModelRuntime` entirely.

Consequences: (a) Anthropic OAuth is unimplemented (`src/oauth/registry.ts` only registers `google`); (b) Google OAuth's login flow works but its **inference leg is dead code** — `ModelRuntime.prepareRequest` throws `Provider is not configured: google` before the shim runs, because the token isn't in the slot `getAuth` reads, and no test ever exercised a real completion.

Anthropic subscription login is the highest-value target (PiDroid defaults to `anthropic`), and — unlike Google — Anthropic's built-in provider **natively supports OAuth Bearer** (it sniffs the `sk-ant-oat…` token and sets `Authorization: Bearer` + the Claude-Code identity/beta headers itself). So Anthropic can go fully `ModelRuntime`-native, which both delivers the feature and proves the plumbing unification end-to-end.

## 2. Upstream mechanics (verified against installed 0.80.10)

- **`ModelRuntime.login(providerId, "oauth", interaction): Promise<Credential>`** → pi-ai `provider.auth.oauth.login(interaction)`.
- **`AuthInteraction`** (`pi-ai/dist/auth/types.d.ts`): `prompt(p: AuthPrompt): Promise<string>` (kinds: `text` | `secret` | `select` | `manual_code`) and `notify(e: AuthEvent): void` (kinds: `info` | `auth_url` | `device_code` | `progress`). This is the bridge surface PiDroid implements.
- **Anthropic's shipped OAuth adapter is Node-locked** — its `login()` starts a `node:http` loopback server (`localhost:53692`) and throws in a Web Worker before any interaction. **But** `refresh()`, `toAuth()`, and PKCE (`generatePKCE`, Web Crypto) are all worker-safe as shipped.
- **Escape hatch:** `registerBundledOAuthFlowLoaders({ anthropic, openaiCodex, githubCopilot, xai, radius })` (the same mechanism Bun's standalone build uses) lets us supply a **custom `anthropic` flow** whose `login()` uses `pidroid://oauth-callback` instead of loopback. The type requires **all five** loaders, so the other four get thin passthroughs (they delegate to the default dynamic import / throw a clear "not supported on this platform" — they're never invoked in PiDroid today).
- **`getAuth()` auto-refresh** (`pi-ai/dist/auth/resolve.js` `resolveStoredOAuth`): when `Date.now() >= credential.expires`, it calls `credentials.modify(providerId, …)` → `oauth.refresh(current)` under the store lock (double-checked to avoid concurrent double-refresh), writes the refreshed credential back, then `toAuth()` → `{ apiKey: access }`. All worker-safe.
- **Request path:** the Anthropic SDK is constructed fresh per request and picks up `globalThis.fetch` (= PiDroid's `llmFetch`) transparently; it builds `Authorization: Bearer` itself from the OAuth token. **No `llm-fetch` bearer injection needed once the credential is in `CredentialStore`.**

## 3. Design

### 3.1 Custom Anthropic OAuth flow (worker-side)
A `src/oauth/anthropic-flow.ts` exporting an `OAuthAuth`-shaped object registered via `registerBundledOAuthFlowLoaders` at worker init (before first login/getAuth). Its `login(interaction)`:
1. `generatePKCE()` (reuse pi-ai's Web-Crypto helper).
2. Build the authorize URL from pi's known Anthropic constants (`AUTHORIZE_URL = https://claude.ai/oauth/authorize`, `CLIENT_ID` (pi's), `SCOPES` (pi's), `redirect_uri = pidroid://oauth-callback`, PKCE challenge, state).
3. `interaction.notify({ type: "auth_url", url })` → (bridged to main thread) opens the system browser.
4. `interaction.prompt({ type: "manual_code", message, signal })` → resolves when the `pidroid://oauth-callback` redirect is captured (see §3.2). Accept either a bare `code` or the full redirect URL (mirror pi's `parseAuthorizationInput`).
5. Exchange the code for tokens against `TOKEN_URL = https://platform.claude.com/v1/oauth/token` (see §3.3), returning an `OAuthCredential { type:"oauth", access, refresh, expires }`.

`refresh()` and `toAuth()`: **delegate to / reuse pi's shipped Anthropic implementations** (worker-safe as shipped) rather than reimplementing, unless the HTTP-routing constraint (§3.3) forces a custom `refresh` HTTP call. Prefer reuse; only override the HTTP leg.

### 3.2 Worker↔main `AuthInteraction` bridge
`login()` runs in the worker; opening the browser + capturing the redirect are main-thread/native. Implement a `PiDroidAuthInteraction` whose `prompt`/`notify` cross to the main thread via a **Pi RPC UI-request** (the same pattern as the approval flow — `server.requestUI(...)`):
- `notify({type:"auth_url", url})` → main thread invokes the existing `oauth_open_url` Tauri command (system-browser launch).
- `prompt({type:"manual_code"})` → main thread arms the existing deep-link capture (`src/lib/deep-link.ts` / `MainActivity.kt` → `pidroid://oauth-callback`), and resolves the RPC response with the captured code/redirect URL, which resolves the worker-side prompt. CSRF `state` validated as today (`consumeInFlightState`).

This reuses PiDroid's existing native machinery (`oauth_open_url`, the deep-link intent-filter + `MainActivity.kt` bridge, PKCE is now pi's) — only the orchestration moves into the `AuthInteraction`/`login` flow.

### 3.3 Token exchange/refresh HTTP routing (CSP)
The exchange + refresh calls hit `platform.claude.com`, not an LLM endpoint. PiDroid's `connect-src 'self'` CSP blocks renderer/worker cross-origin fetch. **Route these through the existing Rust `oauth_token_exchange` / `oauth_token_refresh` commands** (add the Anthropic token endpoint to `ALLOWED_TOKEN_ENDPOINTS` in `src-tauri/src/oauth_window.rs`). This keeps the security boundary intact and reuses proven code. The custom `anthropic-flow` `login`/`refresh` therefore call these Tauri commands (via the worker→main proxy) rather than a raw `fetch`.

### 3.4 Storage + retiring the shim
- On successful `login`, the `OAuthCredential` is returned by `ModelRuntime.login` and persisted through the `StrongholdCredentialStore` (pi-ai persists it via `credentials.modify` inside login/getAuth). It lives at the `CredentialStore` blob key, **not** the old `oauth.anthropic.*` keys.
- `getAuth("anthropic")` now resolves the bearer + refreshes it. **Remove the `activeProviderId==="anthropic"` bearer injection from `llm-fetch.ts`** (and the hardcoded `setLlmActiveProvider("anthropic")` default at `worker.ts`, RPC `set_active_provider` mirror — audit each). The Google path in `llm-fetch.ts` stays untouched (dead code for now; removed when Google is completed).

### 3.5 UI trigger
A "Sign in with Claude" affordance (SettingsView, alongside the existing provider auth UI) → an RPC command → the worker calls `modelRuntime.login("anthropic", "oauth", piDroidAuthInteraction)`. On success, refresh model availability (Anthropic models become usable) and reflect signed-in state; a sign-out calls `modelRuntime.logout("anthropic")`.

## 4. Files (create / modify)

- **Create:** `src/oauth/anthropic-flow.ts` (custom `OAuthAuth`), `src/agent/auth-interaction.ts` (worker-side `PiDroidAuthInteraction` bridging over RPC).
- **Modify:** `src/agent/worker.ts` (register bundled OAuth loaders before runtime use; drop the hardcoded `setLlmActiveProvider("anthropic")`), `src/agent/llm-fetch.ts` (remove Anthropic bearer injection), `src/agent/pi-rpc-server.ts` (a `login_provider`/`logout_provider` RPC + wire the `AuthInteraction` UI-request; `set_active_provider` audit), `src/pi-rpc/types.ts` + `client.ts` (new commands + the login UI-request event), `src/ui/SettingsView.tsx` ("Sign in with Claude"), `src-tauri/src/oauth_window.rs` (`ALLOWED_TOKEN_ENDPOINTS` += Anthropic).
- **Register-all-five:** the `registerBundledOAuthFlowLoaders` call needs passthrough loaders for `openaiCodex`/`githubCopilot`/`xai`/`radius` (delegate to default or a clear-throw stub).

## 5. Tests

Android is **mandatory** (worker + RPC + Rust + native deep-link).
- **Unit:** the custom `anthropic-flow.login()` drives the `AuthInteraction` calls in order (notify auth_url → prompt manual_code → exchange) against a fake interaction + mocked token-exchange command; PKCE + state/CSRF; the passthrough loaders; the RPC `login_provider` handler invokes `modelRuntime.login`.
- **Playwright:** "Sign in with Claude" → mocked `oauth_open_url` + a simulated `pidroid://oauth-callback` deep-link (existing `tauri-mock` + deep-link fixtures) → assert the credential lands in the `CredentialStore` (test seam) and Anthropic shows signed-in; sign-out clears it.
- **Android:** real deep-link capture (`tests/android/deep-link.spec.ts` pattern) + Stronghold round-trip; with `PIDROID_MOCK_LLM`, assert `getAuth("anthropic")` yields a bearer and a mock Anthropic completion succeeds *without* the llm-fetch shim.
- **Journey:** sign in → select an Anthropic model → send a prompt (mock LLM) → **restart the worker** → still signed in + model usable; and an expired-credential path → `getAuth` auto-refreshes (mock the refresh command) and the request succeeds.

## 6. Constants

Reuse pi-ai's Anthropic OAuth constants rather than hardcoding our own where possible (import from the flow module if exported; otherwise mirror with a source comment): `AUTHORIZE_URL`, `TOKEN_URL`, `CLIENT_ID`, `SCOPES`. Redirect URI is PiDroid's `pidroid://oauth-callback`.

## 7. Risks & open questions

- **The 5-loader-all-required constraint:** `registerBundledOAuthFlowLoaders` types require all five. Confirm passthroughs for the unused four don't break anything (they're never invoked); a clear-throw is acceptable.
- **Reuse vs. reimplement `refresh`/`toAuth`:** prefer reusing pi's (worker-safe), but if `refresh` must route its HTTP through Rust (§3.3), we override only that leg. Confirm pi's `refresh` uses the global `fetch` (routable) vs. something unroutable.
- **`manual_code` bridge timing:** the worker-side `prompt` must stay pending across the browser round-trip; ensure the RPC UI-request supports a long-lived pending response + cancellation (`AuthInteraction.signal`).
- **Migration to the new storage slot:** any existing `oauth.anthropic.*` data is irrelevant (Anthropic OAuth was never implemented), so no data migration needed — but confirm no stale reader.
- **`setActiveProvider`/`llm_set_active_provider` semantics:** these also gate which URL Rust `net_fetch`/`llm_request` may hit. Retiring the *bearer* shim must NOT remove the Rust URL-gate for Anthropic. Audit carefully.

## 8. Out of scope

- **Google OAuth completion** — needs the token routed through `CredentialStore` **and** a custom Gemini API implementation (the built-in provider + `@google/genai` are hard-locked to `x-goog-api-key`; it can't carry a Bearer). Its own spec/effort. Google's current (non-functional-for-inference) path is left untouched here.
- Other upstream OAuth providers (Copilot, Codex, xAI) — the mechanism generalizes, but out of scope for this spec.

## 9. Dependencies

- **Pi 0.80.10 migration (PR #56) merged and green** — provides `ModelRuntime`, `StrongholdCredentialStore`, and the RPC/worker wiring this builds on. Implementation starts after that merge; this branch rebases onto the merged `main` at that point.
