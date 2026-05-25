# APK Bugs & Journey Test Infrastructure

**Date:** 2026-05-24  
**Branch:** `claude/apk-bugs-test-gaps-DLQKD`

## Context

Six bugs found on the real APK that passed a full green test suite. Root cause: the E2E test layer covered individual features in isolation but never cross-feature user workflows. Every reported bug lived at a seam between features.

## Root Causes of the Reported Bugs

### Bugs 1 & 2 & 3 — Session load / session save / history after tab nav
`ChatView.tsx:673` had `// Message replay (get_messages) is deferred to Phase 4b.` The worker's `SessionManager.continueRecent()` correctly resumed the session, but ChatView never called `get_messages` on mount. Every mount started with `messages = []`.

**Fix:** Implemented Phase 4b: `fetchHistory()` on mount and on `session_switched` event, converting upstream `AgentMessage[]` to `ChatEntry[]` via `extractHistoryText()`.

### Bug 4 — Model switch in settings → spurious compaction banner → can't send
**Status:** Journey test written; will diagnose after test run. Suspected cause: `set_model` on the upstream session emits events (possibly `session_switched` or compaction events) while ChatView is unmounted (user is on Settings tab). After history hydration (bug 3 fix) some of these symptoms may resolve; the journey test will confirm.

### Bug 5 — Thinking level not saved
`pi-rpc-server.ts set_thinking_level` called `currentSession.setThinkingLevel(level)`, which internally only calls `settingsManager.setDefaultThinkingLevel()` when `isChanging = true` (effectiveLevel ≠ previousLevel). After a restart, a resumed session already has the correct level in memory (from JSONL replay), so `isChanging = false` and the SettingsManager write was skipped on re-save.

**Fix:** Handler now explicitly calls `currentSession.settingsManager.setDefaultThinkingLevel(command.level)` as belt-and-suspenders, idempotent.

Also: the Android `settings-persistence.spec.ts` claimed to test thinking level but the code only asserted model/provider — the thinking level assertion was added.

### Bug 6 — No interrupt affordance
`client.abort()` existed on the RPC client and the worker handler was wired. There was simply no UI button. 

**Fix:** Added a Stop button rendered while `isStreaming` is true.

## The Test Gap

The test suite's three-layer policy was correct in structure, but the E2E layer had been interpreted too narrowly: test each feature on its own tab. Every reported bug required a _sequence_ that crosses two features.

**Answer to "is it missing test cases or a new test level?"** — Missing test cases within the E2E layer. We do not need a fourth test tier. We need the E2E layer to include a **journey spec category** — Playwright tests simulating complete user workflows spanning multiple tabs.

**Development practice change:** Write the journey test before implementing the feature, using it as the acceptance criterion. Any UI task that involves navigating between tabs, or a setting in one tab affecting another tab's behavior, must ship with a journey spec.

## What Was Shipped

### Phase C — Documentation (committed first)
- `docs/dev/test-infrastructure.md`: Added "Journey Tests" section
- `AGENTS.md`: Added journey tests as layer #4 in coverage requirements

### UX Review Agent — Comprehensive journey test suite
8 new `tests/e2e/*-journey.spec.ts` files covering all user-visible flows:
- `core-chat-journey.spec.ts` — full send/stream/receive loop
- `tab-navigation-journey.spec.ts` — state preservation across tab switches (directly covers bug 3)
- `session-lifecycle-journey.spec.ts` — create/switch/rename/fork/delete
- `settings-chat-journey.spec.ts` — settings → chat interaction (covers bugs 4, 5)
- `input-states-journey.spec.ts` — editor state in all conditions
- `new-session-flow-journey.spec.ts` — /clear and New session button
- `oauth-api-keys-journey.spec.ts` — credential setup flows
- `session-persistence-journey.spec.ts` — reload and resume (covers bugs 1, 2)

### Gap-filling for specific bugs
Three tests added to cover bugs not yet addressed by the UX review output:
- `session-persistence-journey`: "chat messages from previous session visible after reload" (bugs 1/2)
- `settings-chat-journey`: "model switch does not leave input locked or show spurious compaction banner" (bug 4)
- `input-states-journey`: interrupt button visible + click re-enables input (bug 6)

### Phase B — Bug fixes
- `src/ui/ChatView.tsx`: `fetchHistory()` on mount + `session_switched`, Stop button, `extractHistoryText()` helper
- `src/agent/pi-rpc-server.ts`: belt-and-suspenders `setDefaultThinkingLevel` call
- `tests/android/settings-persistence.spec.ts`: added `SAVED_THINKING_LEVEL` + assertion
- `tests/pi-rpc-queue.test.ts`: mock session now includes `settingsManager.setDefaultThinkingLevel`

## Remaining Work

### Bug 4 diagnosis
Run the new `settings-chat-journey.spec.ts` test "model switch does not leave chat input locked…" to observe the exact failure mode. Fix based on observed behavior.

### Android verification
Run `npm run test:android:bash` (smoke) then `npm run test:android` (full suite) including the new `settings-persistence.spec.ts` thinking level assertion.

### Journey tests are red
The journey tests are expected to fail where the feature is incomplete (history hydration now fixed; interrupt button now added). After the fixes in this branch are merged, the full journey suite should be green.

## Key Files Changed

| File | Change |
|---|---|
| `src/ui/ChatView.tsx` | Phase 4b history hydration, Stop button |
| `src/agent/pi-rpc-server.ts` | `set_thinking_level` persistence belt-and-suspenders |
| `tests/android/settings-persistence.spec.ts` | Added thinking level persistence assertion |
| `tests/pi-rpc-queue.test.ts` | Mock session settingsManager |
| `tests/e2e/*-journey.spec.ts` (8 new) | Comprehensive user journey specs |
| `docs/dev/test-infrastructure.md` | Journey tests section |
| `AGENTS.md` | Layer #4 in coverage requirements |
