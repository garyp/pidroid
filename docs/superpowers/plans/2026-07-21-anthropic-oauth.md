# Anthropic Subscription OAuth Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Let a user sign in with a Claude Pro/Max subscription (Anthropic OAuth) so Anthropic models authenticate through `ModelRuntime`, retiring the `llm-fetch` bearer shim for Anthropic.

**Architecture:** Register a PiDroid-custom Anthropic OAuth flow via pi-ai's `registerBundledOAuthFlowLoaders` hatch (pi's shipped Anthropic `login()` is Node-loopback-locked and throws in a Web Worker). Its `login()` bridges to the main thread over a Pi RPC UI-request that reuses PiDroid's existing `oauth_open_url` + `pidroid://oauth-callback` deep-link machinery, and exchanges the code via the existing Rust `oauth_token_exchange`. The resulting `OAuthCredential` is stored in the `StrongholdCredentialStore`, after which `ModelRuntime.getAuth("anthropic")` resolves the bearer and auto-refreshes it, and the Anthropic SDK sets `Authorization: Bearer` itself.

**Tech Stack:** TypeScript (strict, `verbatimModuleSyntax`), React 19, Tauri 2.x (Rust), Vitest (node env), Playwright, Android emulator suite, `@earendil-works/pi-*` `0.80.10`.

**Spec:** `docs/superpowers/specs/2026-07-21-anthropic-oauth.md`

**Branch/worktree:** `worktree-oauth-anthropic` (based on the Pi 0.80.10 migration branch — carries `ModelRuntime`/`StrongholdCredentialStore`). Rebase onto merged `main` after PR #56 lands.

## Global Constraints

- Deps at `@earendil-works/pi-*` `^0.80.10`. `import type` for type-only symbols (`verbatimModuleSyntax`, `noUnusedLocals`/`noUnusedParameters` on).
- **Android verification is mandatory** for changes to `src/agent/**`, `src-tauri/src/**`, `src/lib/worker-tauri-host.ts`, `src/agent/worker-tauri-proxy.ts`, and the Android native deep-link path — run `npm run test:android` before declaring such a task done. Unit tests are not sufficient.
- **Reuse PiDroid's existing OAuth native machinery** (`oauth_open_url`, `src/lib/deep-link.ts`, `MainActivity.kt` intent-filter, PKCE/state) — do NOT add a second browser-launch or redirect-capture mechanism.
- **Route token exchange/refresh HTTP through Rust** (`oauth_token_exchange`/`oauth_token_refresh` + `ALLOWED_TOKEN_ENDPOINTS`), never a raw cross-origin `fetch` from the worker (CSP `connect-src 'self'`).
- **Do NOT touch the Google OAuth path** (`src/oauth/google.ts`, `registry.ts` google entry) — it's a separate deferred effort. Leaving its now-dead `llm-fetch` branch in place is fine.
- **Preserve the Rust URL-gate.** `llm_set_active_provider` / `setLlmActiveProvider` gate which URL `llm_request`/`net_fetch` may hit. Retiring the *bearer* injection must NOT remove the URL-gate for Anthropic. Audit before deleting anything in `llm-fetch.ts`.
- Default model unchanged (`anthropic`/`claude-haiku-4-5`).
- **Test commands:** `npm test`, `npx vitest run tests/<file>`, `npm run build`, `npm run test:android`, `npx playwright test tests/e2e/<file>` (Chromium works directly here), `cargo test` (from `src-tauri/`).
- Commit after each task's tests pass. Work on branch `worktree-oauth-anthropic`.

## Verified upstream facts (grounding — from installed 0.80.10)

- `ModelRuntime.login(providerId, type: "oauth"|"api_key", interaction: AuthInteraction): Promise<Credential>` and `logout(providerId): Promise<void>`.
- `AuthInteraction`: `prompt(p: AuthPrompt): Promise<string>` (kinds `text`|`secret`|`select`|`manual_code`), `notify(e: AuthEvent): void` (kinds `info`|`auth_url`|`device_code`|`progress`), optional `signal?: AbortSignal`.
- `OAuthAuth`: `{ name; loginLabel?; login(interaction): Promise<OAuthCredential>; refresh(cred, signal?): Promise<OAuthCredential>; toAuth(cred): Promise<ModelAuth> }`. `OAuthCredential = { type:"oauth", access, refresh, expires, [k]:unknown }`.
- `registerBundledOAuthFlowLoaders(loaders)` where `loaders` requires ALL of `{ anthropic, openaiCodex, githubCopilot, xai, radius }` (each a `() => OAuthAuth`-ish flow object). Import from `@earendil-works/pi-ai` (confirm exact export path at implementation).
- `getAuth`/`resolveStoredOAuth` auto-refreshes under the store lock when `Date.now() >= cred.expires`, persisting the refreshed credential via `credentials.modify`.
- Anthropic provider request code sniffs the `sk-ant-oat…` token shape and sets `Authorization: Bearer` + Claude-Code headers itself; it picks up `globalThis.fetch` (= PiDroid's `llmFetch`). `toAuth` returns `{ apiKey: access }`.
- Anthropic OAuth constants live in pi's `dist/auth/oauth/anthropic.js` (`AUTHORIZE_URL = https://claude.ai/oauth/authorize`, `TOKEN_URL = https://platform.claude.com/v1/oauth/token`, `CLIENT_ID` (base64-decoded), `SCOPES`). Reuse if importable; else mirror with a source+version comment.

---

## Task 1: Allow the Anthropic token endpoint in Rust

**Files:**
- Modify: `src-tauri/src/oauth_window.rs` (`ALLOWED_TOKEN_ENDPOINTS`)
- Test: `src-tauri/src/oauth_window.rs` (`#[cfg(test)]`) or the nearest existing Rust test module

**Interfaces:**
- Produces: `oauth_token_exchange`/`oauth_token_refresh` accept `https://platform.claude.com/v1/oauth/token`.

- [ ] **Step 1: Read `src-tauri/src/oauth_window.rs`** to see the exact `ALLOWED_TOKEN_ENDPOINTS` shape and how it's checked, and whether an existing `#[test]` covers the allowlist.

- [ ] **Step 2: Write/extend the failing Rust test**

Add a test asserting the Anthropic token URL is allowed and a bogus URL is rejected (mirror the existing allowlist test shape):
```rust
#[test]
fn anthropic_token_endpoint_is_allowed() {
    assert!(is_allowed_token_endpoint("https://platform.claude.com/v1/oauth/token"));
    assert!(!is_allowed_token_endpoint("https://evil.example.com/token"));
}
```
(Match the real predicate name/signature found in Step 1.)

Run: `cd src-tauri && cargo test anthropic_token_endpoint`
Expected: FAIL.

- [ ] **Step 3: Add the endpoint** to `ALLOWED_TOKEN_ENDPOINTS` (Anthropic's `https://platform.claude.com/v1/oauth/token`).

- [ ] **Step 4: Run the test**

Run: `cd src-tauri && cargo test anthropic_token_endpoint`
Expected: PASS. Also `cd src-tauri && cargo check`.

- [ ] **Step 5: Commit**

```bash
git add src-tauri/src/oauth_window.rs
git commit -m "feat(oauth): allow Anthropic OAuth token endpoint in Rust allowlist"
```

---

## Task 2: The worker-side `AuthInteraction` bridge

Bridge pi's `AuthInteraction.prompt`/`notify` (called inside the worker during `login()`) to the main thread over a Pi RPC UI-request that drives the browser + deep-link capture.

**Files:**
- Create: `src/agent/auth-interaction.ts`
- Test: `tests/agent/auth-interaction.test.ts`

**Interfaces:**
- Consumes: a `requestUI<T>(method, params): Promise<T>` function (the same the worker already uses for approvals — find it in `pi-rpc-server.ts`/`worker.ts`), and `AuthInteraction`/`AuthPrompt`/`AuthEvent` types from `@earendil-works/pi-ai`.
- Produces: `createPiDroidAuthInteraction(requestUI, opts?): AuthInteraction`.

- [ ] **Step 1: Read** how the worker currently issues a UI request to the main thread (grep `requestUI`, `server.requestUI`, the approval flow in `src/agent/pi-rpc-server.ts` and `src/agent/worker.ts`) so the bridge uses the same channel/shape.

- [ ] **Step 2: Write the failing test**

```ts
import { describe, it, expect, vi } from "vitest";
import { createPiDroidAuthInteraction } from "../../src/agent/auth-interaction";

it("notify(auth_url) issues an oauth UI-request to open the browser", async () => {
  const requestUI = vi.fn().mockResolvedValue({ result: "ok" });
  const ai = createPiDroidAuthInteraction(requestUI);
  ai.notify({ type: "auth_url", url: "https://claude.ai/oauth/authorize?x=1" });
  expect(requestUI).toHaveBeenCalledWith(
    expect.stringMatching(/oauth/i),
    expect.objectContaining({ kind: "auth_url", url: "https://claude.ai/oauth/authorize?x=1" }),
  );
});

it("prompt(manual_code) resolves with the captured code from the main thread", async () => {
  const requestUI = vi.fn().mockResolvedValue({ code: "authcode123" });
  const ai = createPiDroidAuthInteraction(requestUI);
  const code = await ai.prompt({ type: "manual_code", message: "waiting for redirect" });
  expect(code).toBe("authcode123");
  expect(requestUI).toHaveBeenCalledWith(
    expect.stringMatching(/oauth/i),
    expect.objectContaining({ kind: "manual_code" }),
  );
});

it("prompt rejects when the main thread reports cancellation", async () => {
  const requestUI = vi.fn().mockResolvedValue({ cancelled: true });
  const ai = createPiDroidAuthInteraction(requestUI);
  await expect(ai.prompt({ type: "manual_code", message: "x" })).rejects.toThrow();
});
```

Run: `npx vitest run tests/agent/auth-interaction.test.ts`
Expected: FAIL (module missing).

- [ ] **Step 3: Implement `src/agent/auth-interaction.ts`**

```ts
import type { AuthInteraction, AuthPrompt, AuthEvent } from "@earendil-works/pi-ai";

/** The UI-request method name PiDroid uses for OAuth interaction (main thread handles it). */
export const OAUTH_UI_METHOD = "oauth_interaction";

type RequestUI = <T>(method: string, params: unknown) => Promise<T>;

/**
 * Bridges pi's AuthInteraction (called inside the worker during ModelRuntime.login)
 * to the main thread, where the browser launch + pidroid://oauth-callback capture live.
 * notify() is fire-and-forget; prompt() blocks until the main thread returns a result.
 */
export function createPiDroidAuthInteraction(requestUI: RequestUI): AuthInteraction {
  return {
    notify(event: AuthEvent): void {
      // fire-and-forget; ignore the promise
      void requestUI(OAUTH_UI_METHOD, { kind: event.type, ...event });
    },
    async prompt(prompt: AuthPrompt): Promise<string> {
      const res = await requestUI<{ code?: string; value?: string; cancelled?: boolean }>(
        OAUTH_UI_METHOD,
        { kind: prompt.type, ...prompt },
      );
      if (res.cancelled) throw new Error("OAuth interaction cancelled");
      const out = res.code ?? res.value;
      if (out == null) throw new Error("OAuth interaction returned no value");
      return out;
    },
  };
}
```

(Adapt the `requestUI` signature/return convention to whatever the worker's real UI-request helper uses — the test's `requestUI` mock should mirror it.)

- [ ] **Step 4: Run the test** — Expected PASS.

- [ ] **Step 5: Commit**

```bash
git add src/agent/auth-interaction.ts tests/agent/auth-interaction.test.ts
git commit -m "feat(oauth): worker-side AuthInteraction bridge to main-thread UI-request"
```

---

## Task 3: The custom Anthropic OAuth flow

An `OAuthAuth`-shaped object whose `login()` runs in the worker, uses PKCE + the `AuthInteraction` bridge + `pidroid://oauth-callback`, and exchanges the code via the Rust command.

**Files:**
- Create: `src/oauth/anthropic-flow.ts`
- Test: `tests/oauth/anthropic-flow.test.ts`

**Interfaces:**
- Consumes: an `exchange`/`refresh` token-HTTP function that routes through Rust (inject it so tests can fake it); pi's `generatePKCE` (import from pi-ai if exported, else a small Web-Crypto helper — reuse PiDroid's existing `src/oauth/pkce.ts`); `AuthInteraction`, `OAuthCredential` types.
- Produces: `createAnthropicOAuthFlow(deps): OAuthAuth` where `deps` supplies the Rust-routed token exchange/refresh + PKCE.

- [ ] **Step 1: Read** `src/oauth/pkce.ts`, `src/oauth/flow.ts`, `src/oauth/callback-handler.ts` (how PiDroid builds authorize URLs, does PKCE, calls `oauth_token_exchange`), and pi's `dist/auth/oauth/anthropic.js` (the exact `AUTHORIZE_URL`/`TOKEN_URL`/`CLIENT_ID`/`SCOPES` + the authorize-param + exchange shapes). Decide reuse-vs-mirror for the constants.

- [ ] **Step 2: Write the failing test**

Drive `login()` with a fake `AuthInteraction` (recording calls) and a fake token-exchange, asserting the call order and the returned credential:
```ts
it("login: notifies auth_url, prompts manual_code, exchanges, returns an oauth credential", async () => {
  const calls: string[] = [];
  const interaction = {
    notify: (e: any) => { calls.push(`notify:${e.type}`); },
    prompt: async (p: any) => { calls.push(`prompt:${p.type}`); return "authcode123"; },
  };
  const exchange = vi.fn().mockResolvedValue({ access: "sk-ant-oat-x", refresh: "r", expires: 9_999_999_999_000 });
  const flow = createAnthropicOAuthFlow({ exchange, refresh: vi.fn(), pkce: fakePkce });
  const cred = await flow.login(interaction as any);
  expect(cred).toMatchObject({ type: "oauth", access: "sk-ant-oat-x", refresh: "r" });
  expect(calls).toEqual(["notify:auth_url", "prompt:manual_code"]);
  // the authorize URL notified must carry the PKCE challenge + pidroid redirect
  const urlArg = (interaction.notify as any).mock?.calls?.[0]?.[0]?.url
    ?? /* if notify is a plain fn, capture via a spy */ undefined;
});

it("toAuth returns { apiKey: access } (Bearer handled by the provider)", async () => {
  const flow = createAnthropicOAuthFlow({ exchange: vi.fn(), refresh: vi.fn(), pkce: fakePkce });
  expect(await flow.toAuth({ type: "oauth", access: "sk-ant-oat-x", refresh: "r", expires: 1 })).toEqual({ apiKey: "sk-ant-oat-x" });
});

it("refresh calls the injected (Rust-routed) refresh and returns the rotated credential", async () => {
  const refresh = vi.fn().mockResolvedValue({ access: "sk-ant-oat-new", refresh: "r2", expires: 123 });
  const flow = createAnthropicOAuthFlow({ exchange: vi.fn(), refresh, pkce: fakePkce });
  const out = await flow.refresh({ type: "oauth", access: "old", refresh: "r", expires: 0 });
  expect(out).toMatchObject({ type: "oauth", access: "sk-ant-oat-new", refresh: "r2" });
});
```
(Use spies so the authorize-URL assertion can inspect the `notify({type:"auth_url", url})` argument for the PKCE challenge, `redirect_uri=pidroid://oauth-callback`, and `state`.)

Run: `npx vitest run tests/oauth/anthropic-flow.test.ts` — Expected FAIL.

- [ ] **Step 3: Implement `src/oauth/anthropic-flow.ts`**

A `createAnthropicOAuthFlow({ exchange, refresh, pkce })` returning `{ name:"Claude", loginLabel:"Sign in with Claude", login, refresh, toAuth }`:
- `login(interaction)`: `const { verifier, challenge } = await pkce()`; build `state`; build the authorize URL (`AUTHORIZE_URL` + `client_id`, `response_type=code`, `redirect_uri=pidroid://oauth-callback`, `scope`, `code_challenge`, `code_challenge_method=S256`, `state`); `interaction.notify({type:"auth_url", url})`; `const input = await interaction.prompt({type:"manual_code", message, signal: interaction.signal})`; parse `input` (bare code or full redirect URL → extract `code`+`state`, validate `state`); `const tokens = await exchange({ code, verifier, redirectUri })`; return `{ type:"oauth", access: tokens.access, refresh: tokens.refresh, expires: tokens.expires }`.
- `refresh(cred)`: `const t = await refresh({ refreshToken: cred.refresh }); return { type:"oauth", access: t.access, refresh: t.refresh ?? cred.refresh, expires: t.expires }`.
- `toAuth(cred)`: `return { apiKey: cred.access }`.

Keep constants reused-or-mirrored from pi with a source comment.

- [ ] **Step 4: Run the test** — Expected PASS.

- [ ] **Step 5: Commit**

```bash
git add src/oauth/anthropic-flow.ts tests/oauth/anthropic-flow.test.ts
git commit -m "feat(oauth): custom Anthropic OAuth flow (PKCE + AuthInteraction + Rust exchange)"
```

---

## Task 4: Register the flow + Rust-routed token HTTP at worker init

Wire the custom flow into pi via `registerBundledOAuthFlowLoaders` (with passthroughs for the other four providers) and supply the Rust-routed `exchange`/`refresh`.

**Files:**
- Modify: `src/agent/worker.ts`
- Create: `src/oauth/token-http.ts` (thin wrappers over the `oauth_token_exchange`/`oauth_token_refresh` Tauri commands, worker-safe via the tauri proxy)
- Test: `tests/oauth/token-http.test.ts` (unit, mocked invoke)

**Interfaces:**
- Consumes: the worker's `invoke` (Tauri command caller). Produces: `exchangeAnthropicCode(...)`, `refreshAnthropicToken(...)` used by Task 3's flow.

- [ ] **Step 1: Read** `src/agent/worker.ts` around the model-runtime construction (Task 2 of the migration built `modelRuntime`) and how the worker calls Tauri commands (`invoke`), plus `src/oauth/callback-handler.ts`'s existing `oauth_token_exchange` invocation to mirror the request/response shape.

- [ ] **Step 2: Write the failing test** for `token-http.ts` (mock `invoke`, assert it calls `oauth_token_exchange` with the right params and maps the response to `{access, refresh, expires}`). Run → FAIL.

- [ ] **Step 3: Implement `token-http.ts`** (wrap the Tauri commands). Then in `worker.ts`, before the `modelRuntime` is first used for auth, call `registerBundledOAuthFlowLoaders({ anthropic: () => createAnthropicOAuthFlow({ exchange: exchangeAnthropicCode, refresh: refreshAnthropicToken, pkce }), openaiCodex: passthrough, githubCopilot: passthrough, xai: passthrough, radius: passthrough })`. Passthroughs: a `() => { throw new Error("<provider> OAuth not supported in PiDroid") }`-style stub (never invoked). Confirm the exact import + call site ordering (before any `getAuth`/`login`).

- [ ] **Step 4: Run** `npx vitest run tests/oauth/token-http.test.ts` + `npm run build`. Expected: PASS + clean.

- [ ] **Step 5: Commit**

```bash
git add src/agent/worker.ts src/oauth/token-http.ts tests/oauth/token-http.test.ts
git commit -m "feat(oauth): register Anthropic OAuth flow + Rust-routed token HTTP at worker init"
```

---

## Task 5: RPC login/logout + the main-thread OAuth UI-request handler

Add `login_provider`/`logout_provider` RPC, and handle the `oauth_interaction` UI-request on the main thread (drive `oauth_open_url` + deep-link capture).

**Files:**
- Modify: `src/pi-rpc/types.ts` (2 commands + the UI-request shape), `src/pi-rpc/client.ts` (client methods), `src/agent/pi-rpc-server.ts` (handlers: `login_provider` → `modelRuntime.login(provider,"oauth", createPiDroidAuthInteraction(requestUI))`; `logout_provider` → `modelRuntime.logout`), `src/App.tsx` (handle the `oauth_interaction` UI-request: `auth_url` → `oauth_open_url`; `manual_code` → arm deep-link capture + resolve with the captured code)
- Test: `tests/pi-rpc-oauth-login.test.ts` (unit) + reuse the deep-link/oauth fixtures

**Interfaces:**
- Consumes: Task 2's `createPiDroidAuthInteraction`, Task 4's registered flow, the existing `oauth_open_url` + `src/lib/deep-link.ts` capture + `consumeInFlightState` CSRF check.
- Produces: `client.loginProvider("anthropic")` / `logoutProvider("anthropic")`.

- [ ] **Step 1: Read** the existing UI-request plumbing end-to-end: how `server.requestUI` requests reach `App.tsx`, how `App.tsx` currently handles the OAuth deep-link callback (`handleOAuthCallback`, `subscribeDeepLink`, `consumeInFlightState`), and the `oauth_open_url` invoke. The new `oauth_interaction` handler must reuse this capture path (state validation included).

- [ ] **Step 2: Write failing tests** — (a) `login_provider` handler calls `modelRuntime.login("anthropic","oauth", <interaction>)` and returns the result (fake modelRuntime); (b) the `App.tsx` `oauth_interaction` handler, given a simulated `pidroid://oauth-callback` deep-link, resolves the UI-request with the captured `code`. Run → FAIL.

- [ ] **Step 3: Implement** the wire types, client methods, server handlers, and the `App.tsx` `oauth_interaction` handler (open browser on `auth_url`; on `manual_code`, arm the existing deep-link subscription, validate `state`, resolve with `code`; support cancellation via the request's abort). Reuse `oauth_open_url` and the existing capture.

- [ ] **Step 4: Run** the unit tests + `npm run build`. Expected PASS + clean.

- [ ] **Step 5: Commit**

```bash
git add src/pi-rpc/types.ts src/pi-rpc/client.ts src/agent/pi-rpc-server.ts src/App.tsx tests/pi-rpc-oauth-login.test.ts
git commit -m "feat(oauth): login_provider/logout_provider RPC + main-thread OAuth UI-request handler"
```

---

## Task 6: "Sign in with Claude" UI

**Files:**
- Modify: `src/ui/SettingsView.tsx`
- Test: `tests/settings-view.test.tsx` (extend) + Playwright in Task 8

**Interfaces:** Consumes `client.loginProvider`/`logoutProvider` and provider auth status.

- [ ] **Step 1: Read** how `SettingsView.tsx` currently renders provider auth (the API-key inputs + the existing Google OAuth sign-in button, if surfaced) to match the pattern.

- [ ] **Step 2: Write the failing unit test** — a "Sign in with Claude" control renders for Anthropic and calls `client.loginProvider("anthropic")` on click; shows signed-in state + a sign-out that calls `logoutProvider`. Run → FAIL.

- [ ] **Step 3: Implement** the control in the Anthropic provider row (guarded/labeled clearly; add a `data-testid`).

- [ ] **Step 4: Run** the unit test + `npm run build`. Expected PASS + clean.

- [ ] **Step 5: Commit**

```bash
git add src/ui/SettingsView.tsx tests/settings-view.test.tsx
git commit -m "feat(ui): Sign in with Claude (Anthropic OAuth) in Settings"
```

---

## Task 7: Retire the Anthropic bearer shim (preserve the URL-gate)

**Files:**
- Modify: `src/agent/llm-fetch.ts` (remove the Anthropic bearer injection), `src/agent/worker.ts` (drop the hardcoded `setLlmActiveProvider("anthropic")` default IF it existed only for the bearer), audit `set_active_provider` in `pi-rpc-server.ts`
- Test: `tests/llm-fetch.test.ts` (extend)

**Interfaces:** After this, an Anthropic request's bearer comes only from `ModelRuntime.getAuth` (via the stored OAuth credential), not from `llm-fetch`.

- [ ] **Step 1: Read** `src/agent/llm-fetch.ts`, `src/agent/worker.ts` (the `setLlmActiveProvider` calls), and `pi-rpc-server.ts` `set_active_provider`. **Determine which parts are the bearer shim vs. the Rust URL-gate** (`llm_set_active_provider` gating the allowed request URL). ONLY remove the bearer-injection; KEEP whatever preserves the Anthropic URL-gate. If they're entangled, split them so the URL-gate survives.

- [ ] **Step 2: Write/adjust the failing test** — assert that for an Anthropic request `llmFetch` no longer injects `Authorization` from the OAuth store (it passes through the SDK-set header), and that the URL-gate behavior is unchanged. Run → FAIL/adjust.

- [ ] **Step 3: Implement** the removal (bearer only) + keep the URL-gate. Leave the Google branch untouched.

- [ ] **Step 4: Run** `npx vitest run tests/llm-fetch.test.ts` + `npm run build`. Expected PASS + clean.

- [ ] **Step 5: Commit**

```bash
git add src/agent/llm-fetch.ts src/agent/worker.ts src/agent/pi-rpc-server.ts tests/llm-fetch.test.ts
git commit -m "refactor(oauth): retire Anthropic bearer shim; ModelRuntime.getAuth owns it (URL-gate preserved)"
```

---

## Task 8: Playwright E2E — sign-in flow

**Files:**
- Create: `tests/e2e/anthropic-oauth.spec.ts`
- Modify (if needed): `tests/e2e/fixtures/tauri-mock.ts` (mock `oauth_open_url`; feed a simulated `pidroid://oauth-callback` deep-link; the token-exchange command)

**Interfaces:** none new.

- [ ] **Step 1: Read** `tests/e2e/oauth.spec.ts` + the deep-link/tauri-mock fixtures to reuse the simulated-callback pattern.

- [ ] **Step 2: Write the spec** — "Sign in with Claude" → assert `oauth_open_url` invoked with a `claude.ai/oauth/authorize` URL → simulate the `pidroid://oauth-callback?code=…&state=…` deep-link → assert the credential lands in the `CredentialStore` (via the worker test seam) and Anthropic shows signed-in; sign-out clears it. Run it (RED first if the flow isn't wired, then GREEN).

- [ ] **Step 3: Run** `npx playwright test tests/e2e/anthropic-oauth.spec.ts`. Expected PASS.

- [ ] **Step 4: Commit**

```bash
git add tests/e2e/anthropic-oauth.spec.ts tests/e2e/fixtures/tauri-mock.ts
git commit -m "test(e2e): Anthropic OAuth sign-in flow"
```

---

## Task 9: Android verification + journey

**Files:**
- Create: `tests/e2e/anthropic-oauth-journey.spec.ts` (journey) + Android as needed
- No production code unless failures surface.

- [ ] **Step 1: Ensure the emulator is free** (`pgrep -f vitest.android.config`; `adb devices`). Fresh worktree — confirm `npm install` ran and `npm run android:init` has been done (run it if `src-tauri/gen/android` is missing).

- [ ] **Step 2: Write the journey** `tests/e2e/anthropic-oauth-journey.spec.ts`: sign in with Claude (simulated deep-link) → select an Anthropic model → send a prompt (`PIDROID_MOCK_LLM`) and get a reply → **restart the worker** → still signed in + model still usable; plus an expired-credential path → `getAuth` auto-refresh (mock the refresh command) → request succeeds. Run under Playwright → GREEN.

- [ ] **Step 3: Android** — `npm run test:android`. Must pass. Confirm on-device: the real `pidroid://oauth-callback` deep-link capture drives the flow, the credential persists in Stronghold, and (with `PIDROID_MOCK_LLM`) an Anthropic completion succeeds via `getAuth` WITHOUT the llm-fetch bearer shim. If a spec is RED, diagnose (migration×oauth interaction vs. real bug), fix minimally, re-run (respect a 3-cycle budget; run at least once). If genuinely blocked on the emulator, REPORT BLOCKED.

- [ ] **Step 4: Final gate** — `npm test` + `npm run build` clean.

- [ ] **Step 5: Commit**

```bash
git add tests/e2e/anthropic-oauth-journey.spec.ts
git commit -m "test: Anthropic OAuth worker-restart + refresh journey; Android verification"
```

---

## Self-Review

**Spec coverage:** Task 1 → §3.3 (Rust allowlist). Task 2 → §3.2 (AuthInteraction bridge). Task 3 → §3.1 (custom flow). Task 4 → §3.1/§3.3 (register + Rust-routed HTTP). Task 5 → §3.2/§3.5 (RPC + UI-request handler). Task 6 → §3.5 (UI). Task 7 → §3.4 (retire shim, preserve URL-gate). Tasks 8–9 → §5 (tests). Google out-of-scope honored throughout (Constraints + Task 7 leaves the Google branch).

**Placeholder scan:** New modules (Tasks 2–3) carry real code; modifications (Tasks 1,4,5,6,7) give exact files + the precise change intent and direct the executor to read the specific current file to adapt (consistent with subagent-per-task execution). No "TBD"/"add error handling"/"similar to". The `requestUI` signature and the exact `registerBundledOAuthFlowLoaders` import are named lookups against the real code/types, not gaps.

**Type consistency:** `createPiDroidAuthInteraction`/`OAUTH_UI_METHOD` (Task 2) consumed by Task 5. `createAnthropicOAuthFlow({exchange,refresh,pkce})` (Task 3) consumed by Task 4. `exchangeAnthropicCode`/`refreshAnthropicToken` (Task 4) consumed by Task 3's deps. `client.loginProvider`/`logoutProvider` (Task 5) consumed by Task 6.

**Known lookups the executor resolves against the real code (not gaps):** the worker's `requestUI` helper shape (Task 2/5), the exact `registerBundledOAuthFlowLoaders` export + call-site ordering (Task 4), pi's Anthropic OAuth constants + exchange request shape (Task 3), the entanglement of the bearer shim vs. the Rust URL-gate (Task 7), and `App.tsx`'s existing deep-link capture to reuse (Task 5).

**Risk note (front-loaded):** Task 3's unit test is the earliest end-to-end validation of the flow logic; Task 9's Android run is the mandatory real-device gate (native deep-link + Stronghold + getAuth bearer). If Task 3/5 reveals that pi's `ModelRuntime.login` can't drive a long-pending main-thread `manual_code` prompt across the browser round-trip (the chief unknown), escalate before building Tasks 6–9 on top.

---

## CORRECTION (post-Task-4 investigation — supersedes the `registerBundledOAuthFlowLoaders` approach)

`registerBundledOAuthFlowLoaders` is NOT usable: it's a private (non-exported) pi-ai API, it's a module-global mutated on ONE of the **two on-disk pi-ai copies** (ModelRuntime uses the nested copy → registering on PiDroid's top-level import is a silent no-op), and its loaders are Node-only anyway. **Use `ModelRuntime.registerProvider` instead.**

**Corrected recipe:**
1. **Register (Task 4):** `modelRuntime.registerProvider("anthropic", { oauth: createAnthropicOAuthConfig({ exchange, refresh, pkce }) })`. OMIT `models`/`api`/`streamSimple`/`baseUrl`/`apiKey` — the built-in Anthropic catalog + Messages-API impl (with the `sk-ant-oat` Bearer sniff) are inherited via `composeModelProvider`'s `base`. Instance-scoped (no module-global; dual-copy-safe); structural (no `instanceof`). No all-five passthroughs needed.
2. **Task 3 re-shape:** `createAnthropicOAuthConfig(deps)` returns an **`ExtensionOAuthConfig`** (NOT native `OAuthAuth`):
   - `name: string` (e.g. "Claude").
   - `login(callbacks: OAuthLoginCallbacks): Promise<OAuthCredentials>` — build the authorize URL (PKCE, `code=true`, `redirect_uri=pidroid://oauth-callback`, `state`), `callbacks.onAuth({ url, instructions? })`, `const input = await callbacks.onManualCodeInput()`, parse code+state, validate, `const t = await exchange({code, state, verifier, redirectUri})`, return `{ access: t.access, refresh: t.refresh, expires: t.expires }`. (`OAuthLoginCallbacks`: `onAuth`/`onDeviceCode`/`onPrompt`/`onProgress?`/`onManualCodeInput?`/`onSelect`/`signal?`.)
   - `refreshToken(credentials): Promise<OAuthCredentials>` — `const t = await refresh({refreshToken: credentials.refresh})`; return `{ access: t.access, refresh: t.refresh ?? credentials.refresh, expires: t.expires }`.
   - `getApiKey(credentials): string` — return `credentials.access` (the `sk-ant-oat…` token; the built-in Anthropic api turns it into a Bearer).
   The PKCE/authorize-URL/state/exchange LOGIC from the current Task 3 impl is reused verbatim — only the object shape (method names/signatures) changes.
3. **Task 2 UNCHANGED:** keep `modelRuntime.login("anthropic","oauth", piDroidAuthInteraction)` with the native `AuthInteraction` bridge. Upstream `adaptOAuth` (`provider-composer.js`) maps `onAuth→notify({type:"auth_url"})`, `onManualCodeInput→prompt({type:"manual_code"})`, `onProgress→notify({type:"progress"})`, etc. — so the bridge's `notify`/`prompt` are exactly what it drives.
4. **Persistence/resolution AUTOMATIC:** `Models.login` writes the returned credential into the `CredentialStore`; `getAuth("anthropic")` reads it, calls `refreshToken` if expired (under the store lock), then `getApiKey` → `ModelAuth.apiKey` → the `sk-ant-oat` Bearer path.
