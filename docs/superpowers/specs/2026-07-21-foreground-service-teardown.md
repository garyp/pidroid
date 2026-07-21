# Foreground-Service Teardown-on-Settled Spec

**Date:** 2026-07-21
**Status:** Draft (follow-up to the Pi 0.80.10 migration; needs product sign-off on the marked decisions)
**Scope:** Actually stop the Android foreground service when the agent is idle **and** the app is backgrounded, using the `agent_settled` signal plumbed by the Pi 0.80.10 migration. Plus close the foreground-service test-coverage gaps this work touches.

## 1. Background & why this was deferred

The migration (Task 11) adopted the upstream `agent_settled` event end-to-end (wire event, `PiRpcClient.onSettled()`/`isSettled`), but did **not** wire any actual service teardown. The plan had assumed there was an existing `agent_end`-based teardown to *redirect* onto `agent_settled` — there isn't. PiDroid never auto-stops the foreground service today (`stopAgentService()` / the Rust `stop_agent_service` command exist but have **zero callers**). So this is net-new behavior with a real product decision behind it, which is why it wasn't invented mid-migration.

**Correction to an earlier assumption:** there is **no wakelock** anywhere in `AgentService.kt` / the manifest. The service relies solely on Android's foreground-service exemption from background-kill (a persistent notification). So "teardown" means `AgentService.stopSelf()` + notification removal + resetting the `AGENT_SERVICE_RUNNING`/`AGENT_WORKER_READY` atomics in `service_ipc.rs` — not releasing a wakelock.

## 2. The teardown policy (the product decision)

The naive "stop when the agent settles" is wrong: the service exists precisely to keep the worker alive across backgrounding so long runs survive, and tearing down on every idle lull would thrash the worker and risk dropping a session the user is about to continue.

Proposed policy — teardown gated on **settled AND backgrounded AND a grace period**:

| App state | Agent state | Action |
|---|---|---|
| Foreground | any | Service not needed for survival; keep as-is (worker lives in the visible WebView). No teardown timer. |
| Backgrounded | running (not settled) | **Keep the service alive** — this is its entire purpose; let the run finish. |
| Backgrounded | settled | Start a cancellable **grace timer**. If it fires while still backgrounded+settled → `stopAgentService()`. |
| (timer pending) → Foregrounded, or a new prompt starts | — | **Cancel** the grace timer. |

**Decisions needing product sign-off** (⚠️ do not guess):
- **Grace duration.** Suggest **2–5 minutes**. Long enough that a quick app-switch doesn't kill a warm worker; short enough to free resources on genuine idle.
- **Definition of "backgrounded."** Activity `onStop` (fully hidden) vs `onPause` (partially obscured). Recommend `onStop` (a transient overlay shouldn't count).
- **On stop, what does the next foreground do?** Cold-restart the service+worker (accepting a boot delay), or fall back to the in-process worker until the next backgrounding. Recommend cold-restart the service path for consistency; measure the boot cost first.

## 3. Implementation sketch

- **Android lifecycle → JS.** Emit foreground/background transitions to the webview (a Tauri event or a `__pidroid` hook from `MainActivity` `onStart`/`onStop`). PiDroid needs a reliable app-visibility signal; confirm what already exists.
- **Teardown controller (main-thread JS).** A small module subscribing to (a) `client.onSettled()` / `isSettled` and `agent_start`, and (b) the app-visibility signal. Implements the table in §2 with a cancellable timer. On fire → `stopAgentService()` (existing `src/lib/service-transport.ts`).
- **No worker changes** — the `agent_settled` signal is already surfaced on the client by the migration.
- Keep it reversible and off by default behind a setting until validated on-device.

## 4. Test coverage (this is also where we close existing gaps)

Current state (verified): a dedicated `tests/android/foreground-service.spec.ts` (8 tests) already covers service boot, invoke-key handoff, worker boot **inside the service WebView**, UI attach via `createServicePort()`, cold reconnect after `am force-stop`, and notification update. **But** every *other* Android spec force-denies `SYSTEM_ALERT_WINDOW` (`global-setup.ts` + per-spec `bootApp()`) to run in-process, because "the service relay doesn't yet handle all Pi RPC commands end-to-end." So these paths are **untested** and this work should cover them:

1. **A real agent turn through the service transport** (highest value). Extend `foreground-service.spec.ts`: with the overlay permission granted and `PIDROID_MOCK_LLM=1`, send a prompt and assert an assistant reply — exercising `agent_send`/`agent_recv`, `AGENT_SEND_QUEUE`, and the `pollAgentSendMessages` JNI timer for actual chat, not just boot traffic. Verify via CDP-into-main-WebView + logcat markers (the service WebView has no CDP socket).
2. **Backgrounding survival** (the scenario the feature exists for, currently untested). `adb shell input keyevent KEYCODE_HOME` (backgrounds `MainActivity` without killing the process — unlike the existing force-stop), then assert the service is still alive and a prompt still round-trips; bring the Activity back and assert the UI reconnects **without** a fresh worker-boot marker (worker was not restarted). Note: true memory-pressure Activity kills aren't reproducible on-demand in a CI emulator; HOME-then-resume + the existing cold-start-after-force-stop together bracket the real behavior.
3. **The teardown flow itself.** With the policy wired: background + settled + (short test-configured grace) → assert `stop_agent_service` fires and the service stops; and the cancel path (foreground/new-prompt before the timer) → assert it does **not** stop.
4. **Rust unit tests for `service_ipc.rs` / `service_lifecycle.rs`** (currently **zero** `#[test]`s, vs 54 elsewhere in `src-tauri/src`). Unit-test the atomic state machine and `get_agent_service_status` derivation for each `(running, agent_ready, overlay_denied)` combination — cheap, no device needed, and the right layer for the teardown state transitions.

## 5. Risks

- Stopping too eagerly kills a warm worker → grace timer + "cancel on new prompt/foreground" mitigate; validate the grace duration on-device.
- The service-relay "doesn't handle all Pi RPC commands end-to-end" caveat (per the test comments) — test #1 will surface whatever's missing; may expand scope.
- App-visibility signal reliability across Android OEMs — confirm the lifecycle hook fires consistently.

## 6. Rough size

**M** — small JS teardown controller + a lifecycle signal + wiring the existing `stopAgentService` caller, plus 3 emulator test additions and a batch of Rust unit tests. The Rust unit tests and test #1 are worth doing regardless of the teardown policy, since they close standing coverage gaps.
