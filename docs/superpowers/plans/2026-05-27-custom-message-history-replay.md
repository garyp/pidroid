# Custom Message History Replay Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** After a worker restart, historical custom messages (e.g., interactive checklist entries) reappear in the chat UI, matching the Pi TUI's session-resume behaviour.

**Architecture:** The Pi SDK's `buildSessionContext()` walks the full session JSONL branch and returns all messages in order — standard messages (user, assistant, tool_use, tool_result) **and** custom messages (role: "custom") with their `customType`, `content`, `display`, and `details` fields. Currently `get_messages` returns `currentSession.messages`, the live in-progress accumulator that is empty on restart. Switching it to `currentSession.sessionManager.buildSessionContext().messages` gives the main thread the same complete history the Pi TUI gets on resume. `ChatView.messagesFromHistory` already handles `role: "custom"` entries (lines 99–105) — no UI changes are needed.

**Tech Stack:** TypeScript, Pi SDK (`@earendil-works/pi-coding-agent`), Vitest, Playwright.

---

## File Map

| File | Change |
|---|---|
| `src/agent/pi-rpc-server.ts` | One-line change: `get_messages` handler uses `buildSessionContext().messages` |
| `tests/e2e/checklist-reload-journey.spec.ts` | Restore correct assertions + update comments |

---

### Task 1: Restore the reload-journey test to specify the correct behaviour

The test currently asserts `toHaveCount(0)` after reload — a workaround committed while the bug was open. Restore the original passing counts so the test is the acceptance criterion again, then confirm it fails (TDD red step).

**Files:**
- Modify: `tests/e2e/checklist-reload-journey.spec.ts`

- [ ] **Step 1: Update the top-of-file doc comment**

Replace the current "Note on custom message replay" paragraph (lines 14–21) with:

```
 * Note on custom message replay: the Pi SDK's buildSessionContext() includes
 * custom_message entries (written by appendCustomMessageEntry / pi.sendMessage())
 * in its returned messages array.  After a worker restart, get_messages calls
 * buildSessionContext(), so custom messages reappear in the UI alongside standard
 * messages — matching the Pi TUI's session-resume behaviour.
```

- [ ] **Step 2: Restore Phase 2 assertion and comment**

Find the block that currently reads (around line 98):

```typescript
  // Custom messages (the 3 checklist entries from Phase 1) are NOT replayed by
  // the Pi SDK after continueRecent() — they are absent from currentSession.messages.
  // The UI starts empty after reload.
  await expect(page.locator(".msg-checklist")).toHaveCount(0, { timeout: 8_000 });
```

Replace it with:

```typescript
  // The 3 checklist entries from Phase 1 are replayed from OPFS via
  // buildSessionContext() / messagesFromHistory on session_switched.
  await expect(page.locator(".msg-checklist")).toHaveCount(3, { timeout: 8_000 });
```

- [ ] **Step 3: Restore Phase 3 assertions and comments**

Find the block that currently reads (around line 121):

```typescript
  // The todo tool emits a read-only checklist: 1 total (Phase 1 entries are gone after reload).
  await expect(page.locator(".msg-checklist")).toHaveCount(1, { timeout: 15_000 });
  const todoEntry = page.locator(".msg-checklist").nth(0);
```

Replace with:

```typescript
  // The todo tool emits a read-only checklist: now 4 total (3 from Phase 1 + 1 todo).
  await expect(page.locator(".msg-checklist")).toHaveCount(4, { timeout: 15_000 });
  const todoEntry = page.locator(".msg-checklist").nth(3);
```

Find the later count check that currently reads:

```typescript
  await expect(page.locator(".msg-checklist")).toHaveCount(1);
```

Replace with:

```typescript
  await expect(page.locator(".msg-checklist")).toHaveCount(4);
```

- [ ] **Step 4: Run the E2E test to confirm it now fails (red step)**

```bash
cd /path/to/worktree
npx playwright test tests/e2e/checklist-reload-journey.spec.ts --reporter=line
```

Expected: FAIL at the Phase 2 `toHaveCount(3)` assertion — the test gets 0 elements.

- [ ] **Step 5: Commit the failing test**

```bash
git add tests/e2e/checklist-reload-journey.spec.ts
git commit -m "test(e2e): restore reload-journey assertions as acceptance criterion

Custom message replay is the desired behaviour — the test now specifies it
rather than documenting the broken workaround."
```

---

### Task 2: Fix `get_messages` to use `buildSessionContext()`

One-line change in `pi-rpc-server.ts`. The `get_messages` handler currently returns `currentSession.messages` (the live accumulator, empty after restart). Switching to `currentSession.sessionManager.buildSessionContext().messages` walks the full JSONL branch — exactly what the Pi TUI does on session resume.

**Why this is safe for live sessions:** `get_messages` is only called by `fetchHistory()`, which fires once on `session_switched`. It is never called during streaming. `buildSessionContext()` reads the committed JSONL; it does not race with in-progress writes.

**Files:**
- Modify: `src/agent/pi-rpc-server.ts` (line 732)

- [ ] **Step 1: Read the get_messages handler to confirm the exact current text**

Open `src/agent/pi-rpc-server.ts` and find the `case "get_messages":` block. It should look like:

```typescript
    case "get_messages":
      return ackResult(currentSession.messages);
```

Confirm line number before editing.

- [ ] **Step 2: Change the handler to use buildSessionContext()**

Replace:

```typescript
    case "get_messages":
      return ackResult(currentSession.messages);
```

With:

```typescript
    case "get_messages":
      return ackResult(currentSession.sessionManager.buildSessionContext().messages);
```

No imports to add — `currentSession` is already in scope and `sessionManager` is a required property on `AgentSession` (`readonly sessionManager: SessionManager`).

- [ ] **Step 3: Run unit tests to confirm no regressions**

```bash
npm test
```

Expected: all tests pass (same count as before — currently 1052).

- [ ] **Step 4: Run the E2E reload-journey test to confirm it passes (green step)**

```bash
npx playwright test tests/e2e/checklist-reload-journey.spec.ts --reporter=line
```

Expected: PASS. The Phase 2 assertion sees 3 checklist entries; the Phase 3 assertion sees 4.

- [ ] **Step 5: Run the full E2E suite to check for regressions**

```bash
npm run test:e2e
```

Expected: all E2E tests pass.

- [ ] **Step 6: Commit**

```bash
git add src/agent/pi-rpc-server.ts
git commit -m "fix(pi-rpc): replay custom messages after restart via buildSessionContext()

get_messages previously returned currentSession.messages, the live in-memory
accumulator that is empty after continueRecent() restarts the session. Switch
to currentSession.sessionManager.buildSessionContext().messages, which walks
the full JSONL branch and includes custom_message entries — matching the Pi
TUI's session-resume behaviour. ChatView.messagesFromHistory already handles
role:'custom' entries (lines 99-105) so no UI changes are needed."
```

---

## Self-Review

**Spec coverage:**
- ✅ Custom messages reappear after reload (Task 2, Step 2)
- ✅ Ordering is correct — `buildSessionContext()` returns messages in branch order (standard + custom interleaved)
- ✅ Phase 3 coexistence still tested — 3 historical + 1 new todo = 4 (Task 1, Step 3)
- ✅ Test is the acceptance criterion (Task 1)

**Placeholder scan:** None found.

**Type consistency:**
- `buildSessionContext().messages` returns `AgentMessage[]` — same type as `currentSession.messages`. No type changes needed anywhere.
- `currentSession.sessionManager` is `readonly sessionManager: SessionManager` on `AgentSession` — always present, non-optional.

**Edge cases considered:**
- Long sessions: `buildSessionContext()` is O(branch length). Acceptable since it is called once per `session_switched`, never during streaming.
- Entry IDs for replayed custom messages: `messagesFromHistory` assigns `hist-${i}-0` IDs (not the original JSONL `entryId`). Interactive checklist actions use `handlerSubKey` for extension lookup (not `entryId`), so checkbox toggles on replayed entries still work correctly. This is an existing behaviour of `messagesFromHistory` unrelated to this fix.
- No double-counting: historical custom messages come from `buildSessionContext()` via `fetchHistory()`. Live new messages come from `custom_message_appended` events. These are disjoint — events are only emitted for new messages during the current turn, never for historical ones.
