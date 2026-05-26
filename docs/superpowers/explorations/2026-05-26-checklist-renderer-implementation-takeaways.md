# Checklist Renderer Implementation — Takeaways for Extension Custom UI

**Status:** Evidence report. Updates the [extension custom UI exploration](2026-05-21-extension-custom-ui-prd-sketch.md) with concrete data from implementing the checklist renderer + interactive custom-entry mechanism (PR #5, merged May 2026).

---

## What we built (brief)

- A built-in `checklist` React renderer in PiDroid's registry (Option E from the exploration)
- A `custom_entry_action` Pi RPC command that routes checkbox-toggle events from the main thread back to the owning extension in the worker
- `wrapPiForExtension` — a per-extension pi wrapper that injects provenance tags and routes action callbacks
- Session history replay (`messagesFromHistory` + `fetchHistory`) that re-populates the chat UI from `get_messages` after a worker restart

---

## Findings, organized by exploration question

### Option E (built-in renderer library) works and scales cleanly

The registry pattern (`registerMessageRenderer → getMessageRenderer → <CustomMessage>`) held up through the full lifecycle: registration at boot, rendering during streaming, re-rendering from history, coexistence of two different renderer instances (interactive checklist + read-only todo checklist) in the same page session.

The "extensions can't innovate visually" limitation is real but not immediately painful. Both the `todo` extension and the `sample-checklist` extension could express everything they needed with one renderer type. The ceiling will matter when an extension wants, say, a progress bar with an abort button — the current built-in set can't compose that.

**Recommendation still stands:** ship Option E as the default, plan Option B (JSON element-tree) as the escape hatch.

---

### The data mechanism matters more than the renderer mechanism

The exploration framed the central problem as "how do renderer functions cross from the worker to the main thread?" (Gap 2). The implementation revealed a more upstream issue: the choice of entry type controls what data is available at all.

- **`CustomEntry` (`pi.appendEntry`)** → stored as `type: "custom"` in JSONL, invisible to `session.messages`, not in LLM context, not replayed on reload. Correct for undo/redo checkpoints; wrong for anything user-visible.
- **`CustomMessageEntry` (`pi.sendMessage`)** → stored as `type: "custom_message"` in JSONL, appears in `session.messages` as `role: "custom"`, replayed on reload, participates in LLM context via a human-readable `content` string.

We initially used `appendEntry` for checklists, which broke session history replay and prevented LLM awareness. Switching to `sendMessage` fixed both. Gap 2 (renderer registration crossing threads) is still unsolved — but it's now clearly the *second* problem, not the first. **The correct sequencing for future custom-renderer work is: pin down the data mechanism before designing the renderer mechanism.**

---

### Interactivity protocol (open question 2): answered

The `custom_entry_action` Pi RPC pattern works:

1. `<Checklist>` renderer detects a checkbox click, reads `handlerSubKey` from `data`, calls `client.sendCustomEntryAction({ extensionName, handlerSubKey, entryId, action, payload })`
2. Pi RPC server receives the command, looks up the extension in the dispatcher map, calls its registered handler
3. Extension mutates its in-memory state and calls `pi.sendMessage(...)` to emit a new snapshot entry
4. ChatView receives `custom_message_appended`, appends a new `kind: "custom"` entry — the new state appears in chat

Round-trip latency is imperceptible for toggle actions. The `handlerSubKey` pattern (one `onCustomEntryAction` handler per extension, routing by subKey) scales to multiple lists per extension with no extra infrastructure. The `entryId` is passed through so extensions can distinguish which snapshot triggered the action, though `sample-checklist` doesn't currently need it.

**The interactivity model generalizes:** any "user touches rendered output → extension reacts → new entry appears" flow fits this pattern. Button clicks, form submissions, expand/collapse state that needs to persist — all of these could use the same `custom_entry_action` → `sendMessage` cycle.

---

### Dynamic re-rendering (open question 3): snapshot-per-change, not in-place update

Each checkbox toggle creates a new `custom_message` entry in the session JSONL. The previous entry is not mutated or removed. This means the full edit history is preserved, but it also means:

- A checklist that gets 10 toggles produces 11 JSONL entries (1 initial + 10 snapshots)
- The LLM's context window accumulates all 11 content strings
- The chat UI shows all 11 checklist renderings (each as a collapsed/historical snapshot)

This is acceptable for interactive checklists. It would become painful for high-frequency updates (e.g., a progress bar that updates every 100ms). **For any custom type that expects frequent updates, in-place mutation of the most recent entry should be on the table** — but it requires a new Pi RPC surface (`update_custom_message` or similar) that doesn't exist yet.

---

### Persistence and the re-registration window (open question 7): confirmed safe

On page reload, the sequence is:

1. Worker boots → extensions run → `pi.registerMessageRenderer("checklist", ...)` fires
2. `session_start` event fires → extensions reconstruct state from history
3. `session_switched` event fires → ChatView calls `fetchHistory()` → `messagesFromHistory()` maps raw messages to `ChatEntry[]` → `setMessages()` populates the UI

By the time the UI renders historical checklist entries, the renderer is already registered. No fallback flash. The ordering guarantee (extension registration before session events) is worth documenting as a contract, not just an implementation artifact.

---

### State reconstruction on worker restart: works but is manual

Extensions reconstruct in-memory state from history by iterating `ctx.sessionManager.getBranch()` on `session_start` and finding their own entries (identified by `__pidroidExt` provenance tag injected by `wrapPiForExtension`). The pattern works, but each extension must implement its own reconstruction logic.

`sample-checklist` does it in ~15 lines: find all entries where `details.handlerSubKey` exists and `details.__pidroidExt === "sample-checklist"`, group by subKey, keep the last snapshot per subKey. This is mechanical — a framework helper (`reconstructFromHistory<T>(extensionName, customType, keyFn)`) could eliminate the boilerplate for future extensions.

A pre-existing bug in the reconstruction code went undetected for the entire prior implementation because the type filter checked `e.type !== "custom_entry"` when the actual type string was `"custom"` — so reconstruction silently did nothing. The switch to `"custom_message"` fixed it incidentally. **Type string constants for JSONL entry types should be shared symbolic constants, not inline strings, to prevent this class of silent failure.**

---

### Read-only vs interactive: `handlerSubKey` as the signal

The presence of `details.handlerSubKey` in a custom message's data is what distinguishes an interactive checklist (owned by `sample-checklist`, checkboxes enabled) from a read-only one (emitted by `todo`, checkboxes disabled). This wasn't a deliberate design decision — it fell out naturally from the data model. But it's a clean signal and worth formalizing: **if `handlerSubKey` is absent, the renderer treats the entry as display-only.**

The coexistence test confirmed this works correctly: a todo-emitted read-only checklist and a sample-checklist-emitted interactive checklist render in the same chat session without interfering.

---

### LLM context participation: a double-edged benefit

Switching to `CustomMessageEntry` means the LLM can reason about checklist state. The `content` field carries a human-readable text representation (e.g., "Checklist 'groceries':\n[ ] milk\n[x] eggs"). This is good: the LLM can answer "have I checked off milk?" without a tool call.

The cost: every snapshot accumulates in the context window. A checklist with 10 toggles sends 11 `content` strings to the LLM on the next prompt. For most use cases this is fine. For a long-lived list with hundreds of toggles, context bloat could become significant. **Future work: session compaction should be aware of custom message sequences and collapse older snapshots for the same subKey into their latest version.**

---

### SDUI / A2UI direction: data-driven rendering is validated

The current implementation is effectively server-driven UI already: the extension emits a structured data blob (`details: { items, title, handlerSubKey }`), and PiDroid's renderer interprets it. The extension has no knowledge of React, no renderer code of its own.

This validates the SDUI direction from the exploration. The A2UI question (Google's schema vs. a PiDroid-specific one) is still open, but the key implementation patterns — data blob emitted by worker, rendered on main thread by built-in component, click events routed back via typed RPC — are now proven.

One concrete observation relevant to A2UI: A2UI's "action handlers" model (click → structured event with a named action type) matches our `custom_entry_action` pattern closely. If we adopt A2UI's schema for the JSON element-tree escape hatch (Option B), the action-routing infrastructure is already in place.

---

## Updated status on open questions

| # | Question | Status after implementation |
|---|----------|----------------------------|
| 1 | Right vocabulary for built-in renderer library? | `checklist` is the first data point. Registry pattern works. Expand based on extension demand. |
| 2 | Interactivity protocol? | **Answered.** `custom_entry_action` Pi RPC → `onCustomEntryAction` handler → `sendMessage` new snapshot. |
| 3 | Dynamic re-rendering? | Snapshot-per-change works for low-frequency toggles. High-frequency updates need an in-place update API. |
| 4 | System vs user extension trust boundary? | Not yet relevant. Revisit when user-installed extensions become a product surface. |
| 5 | Compatibility with upstream `MessageRenderer` API? | Extensions using `registerMessageRenderer` in worker still don't get cross-thread rendering (Gap 2 is open). PiDroid's built-in registry is the current solution; upstream API is a no-op in PiDroid context. |
| 6 | Streaming custom entries? | Not needed yet. `sendMessage` is atomic; each snapshot is a complete state. Defer until there's a use case. |
| 7 | Persistence / re-registration window? | **Confirmed safe.** Extensions register before `session_switched` fires; no fallback flash. |

---

## What to tackle next (revised recommendation)

1. **Framework helper for state reconstruction.** Mechanical boilerplate that every extension will duplicate. Offer a `reconstructFromHistory<T>(extensionName, customType, keyFn)` helper in extension-host or a shared util.

2. **Shared type string constants.** `"custom_message"`, `"custom"`, `"custom_entry"` as symbolic constants in a shared module. The silent-failure bug (wrong type string in a filter) is too easy to introduce.

3. **Design the JSON element-tree DSL (Option B).** The built-in renderer covers the obvious use cases. The next extension that needs something the built-in set can't express is the right moment to design the escape hatch. Consider A2UI's vocabulary as a starting point.

4. **In-place update API for high-frequency custom entries.** `update_custom_message(entryId, newDetails)` Pi RPC command — mutates the most recent snapshot instead of appending a new one. Important before any progress-bar or live-status-display use cases ship.

5. **Session compaction awareness for custom message sequences.** Collapse older snapshots for the same subKey before sending the context window to the LLM.
