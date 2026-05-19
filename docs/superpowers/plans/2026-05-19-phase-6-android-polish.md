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

This is genuinely a multi-day task. Break into:

**5a. Foreground Service declaration + minimal Rust glue.** Declare the Service in AndroidManifest, write a Kotlin stub that just starts a notification. No agent work yet.

**5b. Hidden WebView in the Service.** Use Android's `WebView` class from Kotlin to create a WebView attached to the Service. Load a minimal HTML that boots the agent worker.

**5c. UI ↔ Service IPC.** Replace the in-WebView MessageChannel between UI and Agent with Tauri IPC commands that the Rust side relays. The Rust side knows about both WebViews (UI + Service) and routes messages.

**5d. Reconnection logic.** When the UI WebView comes to the foreground, it reconnects to the Service. The `PiRpcClient` needs to discover an existing session (via Rust) rather than always booting a new agent.

**5e. Notification UX.** The persistent notification should let the user tap to bring the app to the foreground. Tap target.

Each subtask is ~1 day. T5 alone may be 1 week.

### Test

Smoke test: start a long-running bash command, background the app for 2 minutes, foreground, verify the command is still running (or completed and the result is buffered).

### Commit

Multiple, one per subtask. Final: `feat(android): background sessions via foreground Service`

---

## Task 6: Deep-link handling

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

### Commit

`feat(android): register pidroid:// deep-link scheme`

---

## Task 7: OAuth flow — BLOCKED (tao deep-link panic)

**Status:** Blocked until the tao `get_object_class` NullPtr panic is resolved (see Task 6's SKIP REASON in `tests/android/deep-link.spec.ts`). The OAuth callback flow depends on `pidroid://oauth-callback?code=...` URIs being delivered to our handler. Today they crash the app before our handler runs.

Unblock paths:
- Wait for upstream tao to fix the panic
- Patch tao locally via Cargo `[patch]`
- Implement deep-link intent capture in Kotlin `MainActivity` directly, bypassing the plugin + tao layer

When unblocked, the OAuth implementation work below applies.

### Original plan (blocked — preserved for reference)

**Files:**
- Create: `src/oauth/` — OAuth client logic
- Modify: `src/ui/SettingsView.tsx` — replace "paste API key" with "Sign in with <provider>"
- Modify: `src-tauri/src/oauth_window.rs` — Tauri command to open an OAuth WebView window
- Modify: `src/pi-rpc/types.ts` — OAuth-related commands/events

### Goal

User clicks "Sign in with Anthropic" (or Google etc.); a separate Tauri WebView window opens to the provider's auth page; on success, the redirect to `pidroid://oauth-callback?code=...` flows back through Task 6's deep-link handler; we exchange the code for a token; token goes into Stronghold.

### Steps

1. Pick the first provider (Anthropic recommended — it's our primary use case). Implement just that one in Phase 6; add others incrementally.
2. Implement the Authorization Code + PKCE flow in `src/oauth/anthropic.ts`. Generate code_verifier, store in memory, build the authorize URL, open it via Tauri command.
3. Tauri command `oauth_open_window(url)` creates a new WebView window scoped to the IdP domain (CSP allows only the IdP). User completes auth there.
4. The IdP redirects to `pidroid://oauth-callback?code=...`. Deep-link handler routes to OAuth code-exchange logic.
5. Exchange code for token; persist in Stronghold via the existing credential API.
6. Settings UI updates: replace "Anthropic API Key" input with "Sign in with Anthropic" button. Show signed-in status.
7. Tests: unit tests for PKCE generation, code exchange. E2E tests for the redirect flow (mocked IdP).

### Subtasks

7a. PKCE + URL construction
7b. Tauri OAuth window command
7c. Deep-link → code exchange
7d. Settings UI
7e. Tests

### Commit

Multiple, one per subtask. Final: `feat(oauth): Anthropic OAuth flow with PKCE + deep-link`

---

## Task 8: Performance polish based on Task 1 measurements

**Files:** TBD based on what Task 1 measures.

### Goal

Address whatever Task 1 surfaced. Common culprits:
- Worker boot delays: OPFS init, BashToolEnv module compile
- React re-renders on every chat message: memoization opportunities
- Bundle size impacting first-paint: code-splitting Settings/Diagnostics/Sessions tabs

Don't speculate; let the data drive.

### Commit

Per-fix commits. Tag: `perf(*)`.

---

## Task 9: Final verification + phases-overview update

`npx tsc --noEmit && npx vitest run && npm run test:e2e && npm run test:android && cargo test --manifest-path src-tauri/Cargo.toml`. All green.

Run the real-device smoke checklist on at least one device.

Update phases-overview.md to mark Phase 6 done. Note iOS as the explicit deferral.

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
