# Phase 8/9/10 Coherence Audit

**Date:** 2026-05-21
**Status:** Complete

---

## Conflicts found and resolutions

1. **Phase 9 vs Phase 10 confirm/notify ownership (priority #1).** Phase 10 Task 3 fully re-implemented `confirm` and `notify` (ConfirmDialog, Toast, inline in ExtensionUIHost, new ConfirmParams/NotifyParams types, E2E test) duplicating Phase 9 Tasks 2 and 4. **Resolution:** Phase 10 Task 3 replaced with a gate-check task that verifies Phase 9 Tasks 2 and 4 have landed before proceeding. All Phase 10 construction code removed from Task 3. Phase 10 Architecture and Dependencies headers updated to state Phase 9 owns these methods.

2. **Conflicting ConfirmParams shapes.** Phase 9 defines `{ title?, message, confirmLabel?, cancelLabel?, timeoutMs? }`. Phase 10 defined `{ title, body?, options: readonly string[], timeoutMs? }` — a different interface for the same type name. **Resolution:** Phase 10's definition dropped (Task 3 rewrite). Phase 10's UX doc already uses the Phase 9 shape descriptively; a note added to Task 3 to use Phase 9's ConfirmParams directly.

3. **Phase 9 dependency declaration too vague.** Header said "Phase 8 for Tasks 5-7" without specifying which sub-phase. **Resolution:** Expanded to: Task 6 gates on Phase 8a (Header/WorkingIndicator/Footer); Task 7 gates on Phase 8a (WidgetSlot) + Phase 8c (EditorProps.editorText/EditorApi). Task 5 (editor overlay) noted as independent of Phase 8.

4. **`--warning` token vs `--warn` mismatch.** Phase 9's UX doc and ConfirmDialog/SelectSheet code used `var(--warning)` but Phase 8a's theme token is `--warn`. **Resolution:** Fixed all occurrences in Phase 9 to `var(--warn)`.

5. **Phases overview missing Phases 8/9/10.** The status table and connection graph did not mention the new phases. **Resolution:** Added all five new phases to the status table and extended the "How phases connect" graph with the 8a→8b→8c→9→10 chain.

---

## Dependency declarations — final state

- Phase 9 Tasks 2–5: no Phase 8 dependency (independent UI overlays).
- Phase 9 Task 6: Phase 8a (`Header`, `WorkingIndicator`, `Footer` prop interfaces).
- Phase 9 Task 7: Phase 8a (`WidgetSlot`) + Phase 8c (`EditorProps.editorText`, `EditorApi`).
- Phase 10 `todo-write` (Task 6): Phase 8b `CustomMessage` renderer + Phase 9 Task 7 `setWidget`.
- Phase 10 `web-fetch` (Task 7): Phase 9 Task 4 (`notify`).
- Phase 10 `session-share` (Task 9): Phase 9 Task 4 (`notify`).
- Phase 10 `mobile-defaults` (Task 4) + `undo-redo` (Task 5): Phase 9 Task 2 (`confirm`).

---

## Recommended implementation order

1. Phase 8a (theme tokens, Header, Footer, WorkingIndicator, WidgetSlot)
2. Phase 9 Tasks 1–5 (UX doc, confirm, select, input/notify/open_url, editor overlay — independent of Phase 8)
3. Phase 8b (MessageList, all renderers including CustomMessage)
4. Phase 10 Tasks 1–2 (UX doc, approval ledger — no UI dependency)
5. Phase 10 Task 3 gate-check (verify Phase 9 Tasks 2+4 are in) → Tasks 4–5 (mobile-defaults, undo-redo)
6. Phase 8c (Editor enhancements, theme switching)
7. Phase 9 Tasks 6–7 (setTitle/setWidget etc. — now Phase 8a/8c exist)
8. Phase 10 Tasks 6–9 (todo-write, web-fetch, web-search, session-share — Phase 9 Task 7 now in)

---

## Test coverage consistency

All plans follow three-layer policy (unit, Playwright E2E, Android emulator). Phase 9 Tasks 6-7 note "no new E2E spec until Phase 8 visual surfaces land" — this is an explicit deferral consistent with the policy (the visual regression tests land in Phase 9 Task 9's multi-step journey).

---

## Items flagged for user input

None — all conflicts resolved based on the priority directives supplied.
