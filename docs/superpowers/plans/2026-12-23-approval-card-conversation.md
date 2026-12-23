# Approval Card Conversation Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** An approval card outside its conversation names that conversation and opens it.

**Architecture:** Rust puts the approval's stored thread id on `UiApproval`. Dart takes the title from
`Gateway.conversations()` (as `settings/grants_page.dart` does) and the card draws a row that routes to
`chat:<id>`.

**Tech Stack:** Rust, flutter_rust_bridge, Flutter (`material_ui`).

**Spec:** `docs/superpowers/specs/2026-12-23-approval-card-conversation-design.md`

## Global Constraints

- No stored format changes.
- The title is untrusted: one line, plain text, ellipsized, set apart from the card's own wording.
- Comments describe the code as it is; no ticket or plan labels.
- Ticket: pid-j5rv.

## Review Focus

The link dialog's approval belongs to no conversation and notifications open the Inbox, so the row is on Inbox
cards only: the dialog items below do not apply.

- A very long or right-to-left title: stays on one line and does not reorder the card (Task 2).
- The conversation is renamed or deleted while its card shows: the row follows, or goes (Task 2).
- The titles arrive after the card: the row appears without re-arming the card (Task 2).
- A card opened from a notification: tapping the row closes the dialog, then opens the chat (Task 2).

---

### Task 1: The approval carries its conversation

**Files:**
- Modify: `core/pidroid-core/src/broker/approvals.rs` (`PendingApproval`, `Broker::pending`)
- Modify: `core/pidroid-core/src/ui/api/types.rs` (`UiApproval`), `core/pidroid-core/src/ui/inbox.rs` (`approval_view`)
- Generated: `core/pidroid-core/src/frb_generated.rs`, `ui/lib/src/rust/**`
- Modify: every Dart `UiApproval(` constructor in `ui/test`
- Test: `core/pidroid-core/tests/conversation_grants.rs`

**Interfaces:**
- Produces: `PendingApproval::thread: Option<String>`; `UiApproval.conversation_id: Option<String>`
  (Dart `String? conversationId`), `Some` only when `visible_conversation_id` accepts the thread.

- [ ] **Step 1: Write the failing test** `a_pending_approval_names_its_thread`

```rust
asked(&check(b, "t1", Some("7"), Some("5"), &[write("/files/a.md")]));
asked(&check(b, "t2", None, None, &[write("/files/b.md")]));
let threads: Vec<_> = b.pending().unwrap().into_iter().map(|p| p.thread).collect();
assert_eq!(threads, [Some("5".to_owned()), None]);
```

- [ ] **Step 2:** `cargo nextest run -p pidroid-core --features test-hooks -E 'test(a_pending_approval_names_its_thread)'`. Expected: does not compile (no `thread`).
- [ ] **Step 3:** Add the fields; `pending()` selects `thread` in place of `thread IS NOT NULL`; `approval_view` filters it.
- [ ] **Step 4:** `flutter_rust_bridge_codegen generate` in `ui/`; add `conversationId` where Dart builds a `UiApproval` (`fsApproval` takes `String? conversationId`).
- [ ] **Step 5:** Rerun step 2 (pass), `rustfmt --edition 2021` on the edited Rust files, `flutter analyze` (clean).
- [ ] **Step 6:** Commit.

### Task 2: The row on the card

**Files:**
- Modify: `ui/lib/trusted/approval_card.dart`, `ui/lib/inbox/inbox_page.dart`, `ui/lib/shell.dart` (`InboxPage`, the link dialog)
- Modify: `docs/testing/user-journeys.md`, `ui/integration_test/app_test.dart`
- Test: `ui/test/inbox_test.dart`, `ui/test/shell_test.dart`

**Interfaces:**
- Consumes: `UiApproval.conversationId`.
- Produces: `ApprovalCard({String? conversationTitle, VoidCallback? onOpenConversation})`, the row shown when both
  are set, with `ValueKey('approval-conversation')`; `InboxPage({required void Function(String id) onOpenConversation})`.
  The conversation page passes neither.

- [ ] **Step 1: Write the failing tests** in `inbox_test.dart`:
  - `card_names_its_conversation`: card with `conversationId: '5'`, then titles `{5: 'Trip planning'}` → the row reads
    `Trip planning`; a tap calls `onOpenConversation('5')`.
  - `card_row_follows_the_list`: a rename updates the row; a list without `5` removes it; a card with no
    `conversationId` has no row.
  - `late_title_keeps_the_card_armed`: `Allow` enabled, then the titles arrive → still enabled.
  - `long_title_is_one_line`: a 200-character right-to-left title → the row's `Text` has `maxLines: 1` and
    `TextOverflow.ellipsis`, inside `Directionality.ltr`, with no overflow exception at 320 dp.
- [ ] **Step 2:** In `shell_test.dart`, `dialog_row_opens_the_conversation`: open the link dialog for an approval of
  conversation `5`, tap the row → the dialog is gone and `openConversation('5')` was called.
- [ ] **Step 3:** `flutter test test/inbox_test.dart test/shell_test.dart`. Expected: FAIL.
- [ ] **Step 4:** Implement. The row is an `InkWell` above the card's `what` line (title and `Icons.arrow_forward`),
  enabled whether or not the card is armed. Both hosts keep `{id: title}` from `conversations()`; the shell's callback
  is `_route('chat:$id')`, which closes the dialog.
- [ ] **Step 5:** `flutter test`, `flutter analyze`, `dart format`. Expected: all pass.
- [ ] **Step 6:** Add the row tap to one inbox journey (document and `app_test.dart`), then commit.

### Task 3: Device check

- [ ] Run that journey and its prerequisites, plus `calendar_events` (J52) and `calendar_search_and_event` (J53), with
  `UI_ONLY=… scripts/emulator-selftest.sh ui` (see `docs/agent-memory/journey-subsets.md`). Expected: `failed=0`.
- [ ] Confirm the emulator is deleted, remove any generated `docs/perf/*-cards.md`, close pid-j5rv, open the PR.
