# Phase 6: Android Polish (iOS deferred)

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development to implement this plan task-by-task. Steps use `- [ ]` checkboxes for tracking.

**Goal:** Play Store quality on Android. Performance, background sessions, OAuth, and real-device confidence. iOS is **explicitly deferred** — not in scope for this phase.

**Architecture:** Four mostly-independent threads of work:
1. **Performance** — measure first, then virtualize the message list and profile Worker/WASM startup
2. **Background sessions** — Agent Worker moves to a foreground Android Service so the agent can keep running when the app is backgrounded; UI ↔ Agent talk over Tauri IPC instead of in-WebView MessageChannel
3. **OAuth** — deep-link registration + a separate Tauri WebView window for the OAuth flow, isolated from the agent WebView
4. **Test depth** — Tauri WebDriver integration tests, real-device smoke beyond the emulator

These can land in any order. Most are independently shippable. Background sessions is the largest single task.

**Tech Stack:** Tauri 2.x Android, `tauri-plugin-android-fs` (if needed), WebDriver via `tauri-driver`, real Android device testing via ADB, foreground Android Service for background sessions.

---

## Strategic notes

- **Don't build background sessions before measuring.** Many users may not actually need them in the LLM-coding-agent workflow if responses stream within seconds. Profile first.
- **OAuth is its own multi-day task** because each provider (Anthropic, Google, etc.) has its own quirks. Land deep-link plumbing + a single provider (Anthropic) in this phase; add others incrementally.
- **iOS is out of scope.** Any temptation to "while we're here, abstract for iOS" should be resisted. The Rust + Tauri side will pick up iOS specifics in a later phase when there's a real iOS push.

---

## Task 1: Performance baseline

**Files:**
- Create: `docs/performance/baseline-2026-05.md` (a snapshot doc)
- Create: `src/test-seam.ts` helpers — `getPerfTimings()` to expose internal measurements

### Goal

Measure these metrics on a real Pixel emulator (and a real device if available):
- Cold app launch → first paint (target: <1.5s)
- Cold launch → agent worker ready (target: <3s)
- "Send" tap → first streamed token visible (target: <500ms with mock LLM)
- 100-message scroll: dropped frames? (target: 0)
- 1000-message scroll: same.
- bash `echo hello` end-to-end (target: <300ms)

### Steps

1. Add a `__pidroidTest.getPerfTimings()` test seam that exposes `performance.timing` + custom markers (worker boot, first paint, etc.).
2. Write a CDP-driven benchmark script in `tests/perf/` that boots the app, records timings, and prints a CSV.
3. Run the benchmark on the emulator. Capture results.
4. Run on a real device if available. (Document the device + Android version in the baseline doc.)
5. Save baseline in `docs/performance/baseline-2026-05.md`.

### Commit

`docs(perf): Phase 6 performance baseline (emulator)`

---

## Task 2: Message list virtualization — SKIPPED

> **STATUS: SKIPPED** — see decision below.

**Decision:** Task 2 is skipped based on the Task 1 baseline (commit `b80f81a`):

> 100-msg scroll longtasks: 0  
> 1000-msg scroll longtasks: 0

Scrolling is smooth at 1000+ messages without virtualization. Adding `@tanstack/react-virtual` would be premature optimization. Revisit if:

- A real device (vs the emulator we tested on) shows different scroll behavior
- Sessions routinely exceed 10,000 messages
- A new feature (e.g. embedded images, charts) per-message dramatically changes the per-row cost

The OG plan section is preserved below for reference but marked skipped.

### Original plan (skipped — preserved for reference)

**Files:**
- Modify: `src/ui/ChatView.tsx` (or wherever the message list lives)
- Possibly add a virtualization library (lightweight; `react-window` or `@tanstack/react-virtual`)

### Goal

A session with 1000+ messages should scroll smoothly. Today's flat-render of all messages risks jank on mobile.

### Implementation choice

`@tanstack/react-virtual` (lightweight, mobile-friendly, ~5KB). Alternative: hand-roll an IntersectionObserver-based "render only visible + buffer of 20" pattern. Library is simpler.

### Steps

1. Add `@tanstack/react-virtual` to dependencies (verify license is MIT — yes).
2. Wrap the message list with a virtualizer. Each message gets a stable key from its messageId.
3. Handle dynamic heights: messages with long text need accurate height. Use the library's `measureElement` callback.
4. Add an Android smoke test that creates a session with 200 messages and asserts no dropped frames during scroll (via the `Performance.observe('long-task')` API).
5. Re-run the perf benchmark from Task 1. Compare to baseline.

### Commit

`feat(perf): virtualize message list with react-virtual`

---

## Task 3: Tauri WebDriver integration tests (spec §11 Layer 5)

**Files:**
- Create: `tests/webdriver/` directory
- Modify: `package.json` with a `test:webdriver` script
- Modify: `src-tauri/tauri.conf.json` if necessary

### Goal

Cold launch the actual Tauri Android app, drive it through `tauri-driver` (WebDriver-compatible), and verify the full happy path: launch → settings → enter API key → chat → send message → see response → switch session.

### Steps

1. Set up `tauri-driver` (the Rust binary): `cargo install tauri-driver`. Document the version in `package.json` devDeps or a setup script.
2. Write one initial WebDriver test in `tests/webdriver/happy-path.spec.ts` that:
   - Launches the Android app via `tauri-driver`
   - Navigates Settings → enters a fake API key (or skips, using PIDROID_TEST_SEAM)
   - Switches to Chat
   - Types and sends a message
   - Asserts response appears
3. Run locally to verify. Document the setup in `tests/webdriver/README.md`.
4. Add to the Phase 7 CI workflow as an optional manual-trigger job (Tauri Driver in CI is finicky; don't gate every PR on it).

### Commit

`test(webdriver): Tauri WebDriver happy-path integration test`

---

## Task 4: Real-device smoke beyond emulator (spec §11 Layer 6)

**Files:**
- Create: `docs/release/real-device-checklist.md`
- Modify: scripts to support `adb -s <device-id>` for explicit device targeting

### Goal

Establish a manual real-device test protocol that someone with a real Android phone follows before each release. Not automated — Layer 6 is intentionally manual.

### Steps

1. Write `docs/release/real-device-checklist.md` with a step-by-step:
   - Install the release APK (or sideload)
   - Cold launch, check fonts + colors + insets vs design
   - Enter API key, save, restart app, confirm persistence
   - Send a few messages, verify streaming
   - Run `/bash ls /work`, verify subprocess works on a real device's CPU (which differs from emulator)
   - Fork a session, verify tree view
   - Switch to Settings, change auto-compaction, restart, verify persistence
   - Lock the phone for 1 minute, unlock, verify chat is still alive (smoke test for background lifecycle pre-Task 5)
2. Run the checklist on whatever device(s) are available. Document any findings.
3. Update with new items as gaps emerge.

### Commit

`docs(release): real-device smoke checklist`

---

## Task 5: Background sessions (big task)

**Files:**
- Create: `src-tauri/src/android_service.rs` (or wherever Android-specific Rust lives)
- Modify: `src-tauri/tauri.conf.json` — declare the foreground service
- Modify: `src-tauri/gen/android/app/src/main/AndroidManifest.xml` (generated; need to template the service declaration)
- Modify: `src/pi-rpc/client.ts` — reconnection path (already partially designed per the TODO at `client.ts:67`)
- Modify: `src/agent/worker.ts` — handle reconnection from a fresh process

### Goal

Today the Agent Worker is a Web Worker inside the main WebView. When the user backgrounds the app, Android may pause or kill the WebView. The agent dies mid-conversation.

The spec §4 plan: move the Agent Worker into a **separate hidden WebView** hosted by an **Android foreground Service**. The Service has a persistent notification (e.g., "Pi agent running"), keeping the OS from killing it.

The UI WebView and the agent WebView talk over Tauri IPC (Rust mediates). The agent survives backgrounding; the UI reconnects when it comes back.

### Subtasks

**5a. Foreground Service declaration + minimal Rust glue.** ✅ SHIPPED (`9a2476b`)
Declare the Service in AndroidManifest, write a Kotlin stub that just starts a notification. No agent work yet. Uses `dataSync` foreground service type; `FOREGROUND_SERVICE` + `FOREGROUND_SERVICE_DATA_SYNC` + `SYSTEM_ALERT_WINDOW` permissions declared in the local Tauri plugin's AndroidManifest.

**5b. Hidden WebView in the Service.** ✅ SHIPPED (`d4c3457`)
`AgentService` creates a 1×1 px transparent WebView via `WindowManager TYPE_APPLICATION_OVERLAY` and loads `agent-only.html` (a minimal Vite multi-entry page that boots only the agent worker, no React UI). COOP/COEP headers enable JSPI inside the service WebView. Known limitation at 5b: no `__TAURI_INTERNALS__` injection yet (addressed in 5c).

**5c. UI ↔ Service IPC (initial proxy path).** ✅ SHIPPED (`f36e1f4`)
IPC bridge via `TauriIpcBridge` JavascriptInterface routing service WebView calls through the main WebView's existing Wry connection. Known limitation: proxy requires main Activity to be alive — dies under memory pressure. Superseded by 5c-direct.

**5c-direct. Direct Rust IPC (replaces proxy).** ✅ SHIPPED (`a84dcef`)
`TauriIpcBridge.invoke()` now calls a JNI function `serviceInvoke(callId, cmd, argsJson)` in `service_ipc.rs` which dispatches through Tauri's invoke_handler directly. Results route back via `AgentService.onDirectIpcResult` → `evaluateJavascript` on the service WebView. Requires only `SERVICE_APP_HANDLE` and `JVM_STORE` (both process-lifetime) — survives main Activity destruction. Deletes the `MainWebViewHolder.ServiceIpcResultBridge` intermediate from 5c.

**5d. Reconnection logic / UI wiring.** ✅ SHIPPED (`a84dcef`)
`service_lifecycle.rs` adds `get_agent_service_status` / `start` / `stop_agent_service` / `agent_send` / `agent_recv` Tauri commands. `service-transport.ts` provides `ServiceRpcPortImpl` wrapping those commands for `PiRpcClient`. `App.tsx` service-mode boot: query status → start if needed → poll `agent_ready` → attach `ServiceRpcPort`. Desktop falls back to in-process Worker path (no regression).

**5e. Notification UX.** ⏳ IN FLIGHT (not yet shipped)
The persistent notification should allow the user to tap to bring the app to the foreground. Pending.

### Test

Smoke test: start a long-running bash command, background the app for 2 minutes, foreground, verify the command is still running (or completed and the result is buffered).

### Commit

Multiple per subtask as listed above. Final subtask still pending (5e).

---

## Task 6: Deep-link handling

> **STATUS: SHIPPED** (`b6808b7`, `c82a781`, `57b1b10`) — with workaround for tao#1217.

**Files:**
- Modify: `src-tauri/gen/android/app/src/main/AndroidManifest.xml` — register `pidroid://oauth-callback`
- Create: `src-tauri/src/deep_link.rs` — Tauri command exposing incoming deep-link URIs
- Modify: `src/App.tsx` — subscribe to deep-link events

### Goal

Register `pidroid://oauth-callback` as a deep-link handler so OAuth providers can redirect back to the app.

### Steps

1. Add `<intent-filter>` to AndroidManifest registering the `pidroid` scheme.
2. Wire the Tauri side to receive the URI on resume and emit it as a Tauri event.
3. UI subscribes; routes to the OAuth flow handler (Task 7).
4. Test by manually opening `pidroid://oauth-callback?code=test` from a terminal: `adb shell am start -W -a android.intent.action.VIEW -d "pidroid://oauth-callback?code=test" app.pidroid`.

### tao#1217 workaround (`57b1b10`)

`tao 0.35.2` panics with `NullPtr("get_object_class")` in `ndk_glue.rs` whenever `android.intent.action.VIEW` arrives — both cold-start and hot delivery. The workaround overrides `MainActivity.onCreate` (neutralises the VIEW intent before calling `super`) and `onNewIntent` (intercepts VIEW intents before they reach `WryActivity.Rust.onNewIntent`). URIs are delivered to the WebView via `evaluateJavascript` as a `pidroid-deep-link` CustomEvent. A `__deepLinkBridge` JavascriptInterface provides `notifyReady()` for cold-start replay after the JS listener is registered. The plugin's `on_open_url` / `get_current()` Rust APIs are gated behind `#[cfg(not(android))]` since they are no longer used on Android.

All three deep-link emulator tests pass with this workaround in place.

### Commits

- `b6808b7` — initial deep-link scheme registration + JS helpers
- `c82a781` — Tauri plugin wiring; Android tests skipped for tao bug
- `57b1b10` — Kotlin MainActivity bypass; Android tests unskipped and passing

---

## Task 7: OAuth flow

> **STATUS: SHIPPED** (`3b85f0b`, `327fa6f`) — Google OAuth fully shipped; generic provider registry in place.

**Files:**
- Create: `src/oauth/` — OAuth client logic
- Modify: `src/ui/SettingsView.tsx` — replace "paste API key" with "Sign in with Google"
- Modify: `src-tauri/src/oauth_window.rs` — Tauri command to open the OAuth URL in system browser
- Modify: `src/pi-rpc/types.ts` — OAuth-related commands/events

### Goal

User clicks "Sign in with Google"; the system browser opens to the Google auth page; on success, the redirect to `pidroid://oauth-callback?code=...` flows back through Task 6's deep-link handler; code is exchanged for a token; token goes into Stronghold.

### Provider choice

Google OAuth chosen instead of Anthropic. Per the commit message for `3b85f0b`: Anthropic sent cease-and-desist to third-party OAuth integrations in March 2026 and blocked workspace tokens for third-party apps. **Note: this claim from the implementing agent is unverified and worth fact-checking before relying on it strategically.** Google Identity Platform is stable, supports RFC 8252 private-use URI schemes (`pidroid://oauth-callback`), and the Gemini API accepts user OAuth credentials.

### Subtasks

**7a. PKCE + URL construction.** ✅ SHIPPED (`3b85f0b`) — code_verifier, code_challenge (SHA-256 + base64url, RFC 7636), CSRF state token. In-flight state tracked in memory with single-use enforcement.

**7b. Tauri OAuth window command.** ✅ SHIPPED (`3b85f0b`) — `oauth_open_url` opens the IdP URL via `tauri-plugin-opener` (system browser, RFC 8252 native-app best practice). `oauth_token_exchange` posts to a hardcoded Google token endpoint allowlist — no arbitrary endpoint injection from JS possible.

**7c. Deep-link → code exchange.** ✅ SHIPPED (`3b85f0b`) — `App.tsx` routes `pidroid://oauth-callback` URIs to `handleOAuthCallback`, which validates CSRF state, exchanges the code, decodes the id_token for email/name, and writes all tokens to Stronghold.

**7d. Settings UI.** ✅ SHIPPED (`3b85f0b`) — Google Sign-In section with "Sign in with Google" button when signed out; shows email/display name + "Sign out" when signed in. Polls Stronghold for completion after `oauth_open_url` fires.

**7e. Tests.** ✅ SHIPPED (`3b85f0b`) — 35 unit tests (PKCE, code_challenge known-answer, state token lifecycle, callback parsing). 3 Playwright E2E tests (sign-in full flow, sign-out, CSRF rejection).

**Generic provider registry.** ✅ SHIPPED (`327fa6f`) — `OAuthProviderConfig` interface + `OAUTH_PROVIDERS` registry in `src/oauth/registry.ts`. Callback handler is provider-agnostic. `oauth_token_refresh` command + generic `ALLOWED_TOKEN_ENDPOINTS` in Rust. `src/oauth/refresh.ts` adds `ensureFreshToken(providerId)` with 60s expiry window and `OAuthRefreshError` fail-fast on 4xx.

### Commits

- `3b85f0b` — Google OAuth 2.0 + PKCE flow (subtasks 7a–7e)
- `327fa6f` — generic provider registry, token injection, refresh rotation

---

## Task 8: Performance polish based on Task 1 measurements

> **STATUS: SHIPPED** (`975e3fc`) — target hit (2865ms vs 3000ms goal).

**Files:** `src/agent/worker.ts`, `src/agent/bash-tool-env.ts` (parallel WASM compile), `src/App.tsx` (capture breakdown event), `src/pi-rpc/types.ts` (new event), `types/global.d.ts`.

### Goal

Address whatever Task 1 surfaced. Task 1 baseline: worker boot 4078ms (MISS — target <3000ms). Identified culprit: `BashToolEnv.initialize` compiled 5 WASM modules serially.

### What shipped

- `BashToolEnv.initialize` now compiles all 5 WASM modules concurrently via `Promise.allSettled()`. Boot time: 4078ms → ~2865ms (bashInit alone: ~3900ms → ~2630ms). **Target met.**
- Worker emits a `worker_boot_breakdown` Pi RPC event with per-phase deltas (stronghold, OPFS, modelRegistry, bashInit, etc.). `App.tsx` captures it into `window.__pidroidPerfTimings.workerBootBreakdown`.
- OPFS prune sweep deferred to `queueMicrotask()` (off critical path).
- `docs/performance/baseline-2026-05.md` updated with T8 findings.

### Commit

`975e3fc` — perf(T8): parallel WASM compile + boot breakdown instrumentation

---

## Task 9: Final verification + phases-overview update

> **STATUS: SHIPPED** — commit `e38e3b05b903b3f28bd4674a93b2b48c80c4f710` — 2026-05-20

All suites green on HEAD `e38e3b05`:

| Suite | Result | Duration |
|---|---|---|
| `tsc --noEmit` | pass | ~2s |
| `vitest run` (unit) | 733 passed / 52 files | 2.55s |
| `playwright test` (E2E) | 43 passed | 46.4s |
| `cargo check` | pass | 0.48s |
| `cargo test` | 33 passed | 2.95s |
| `npm run test:android` | 36 passed / 1 skipped / 8 files | 491s |

`npx tsc --noEmit && npx vitest run && npm run test:e2e && npm run test:android && cargo test --manifest-path src-tauri/Cargo.toml`. All green.

Run the real-device smoke checklist on at least one device.

Update `docs/superpowers/plans/2026-05-17-pidroid-phases-overview.md` to mark Phase 6 done. Note iOS as the explicit deferral. Note Task 5e (notification UX) as a known outstanding item.

`docs(phase-6): Phase 6 complete — Android polish (iOS deferred)`

---

## Self-review checklist

- [x] No iOS scope creep anywhere in the tasks
- [x] Background sessions (Task 5) explicitly broken into subtasks because it's genuinely a multi-day endeavor
- [x] OAuth (Task 7) limited to one provider (Anthropic) with explicit "add others incrementally"
- [x] Performance (Task 1) measures BEFORE optimizing (Task 8 follows the data)
- [x] Tasks are mostly independent — can land in any order
- [x] Real-device test (Task 4) is manual; not gating CI

## Estimated effort

| Task | Effort |
|---|---|
| 1. Perf baseline | ~0.5 day |
| 2. Message virtualization | ~1 day |
| 3. Tauri WebDriver integration | ~1-2 days |
| 4. Real-device checklist | ~0.5 day |
| 5. Background sessions | ~5-7 days (the big one) |
| 6. Deep-link handling | ~1 day |
| 7. OAuth flow | ~3-5 days |
| 8. Perf polish | depends on Task 1 |
| 9. Final verification | ~0.5 day |

Total: ~2-3 weeks of focused work. Background sessions and OAuth are the heaviest pieces.
