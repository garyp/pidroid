# The Record of What Waits Implementation Plan (pid-fixt, PR 3)

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Approvals, dialogs and reviews keep "it waits" and "answered, not carried out" in one table, are answered through one call, and an answer given just before PiDroid dies is delivered at the next start, for a dialog too.

**Architecture:** A new `asks` table and the module `asks/`, the only one that writes it: a pure `decide` turns an event into row changes, `apply` runs it in the caller's transaction. The kinds keep their own rows and lose the columns that said the same thing. `App::answer_ask` is a `match` over the three kinds. One function ends a dialog in the runtime (`DialogEnd`).

**Tech Stack:** Rust with rusqlite, flutter_rust_bridge, Dart, one line of TypeScript.

**Spec:** `docs/superpowers/specs/2026-12-29-waiting-on-you-design.md`, sections 3, 6, 7, 11 (PR 3) and 12. The dialog's stored answer: `docs/superpowers/specs/2026-12-29-question-and-answer-in-the-chat.md`, section 2.

## Global Constraints

- What the user sees does not change. `UiInbox` keeps its three lists; `UiAsk` and the renames are PR 4.
- `asks` is written only in `src/asks/`; other modules may read it in a join.
- Move the fact, never copy it: `approvals.delivered`, `ext_runs.input_*` and `reviews.state` go.
- `policy.db` 18 (2.5.0) goes to 20 in one step; 19 is refused. The rewrites for 2.4.0 and earlier run on 2.5.0's form of the tables, before `SINCE_2_5_0`.
- Ending a task is one fixed statement with no kind's logic, and so is the sweep at start, which ends the tasks the runtime no longer has.
- Refusals keep today's words and codes.
- No host function reaches `answer_ask`.
- `UiReview` changes by one field (another thread changes its diff fields).

## Commitments (`docs/architecture.md`)

OD-13: only Rust delivers an answer, to the item shown. OD-8: one table and a `match`, no registry. OD-35: nothing names `ask_user`. Updates keep data: task 2. Nearest existing mechanism: the approvals' stored answer and its delivery at start, made general.

## Upstream, checked 2026-12-29 (`@earendil-works/pi-durable` 1.12.0, as pinned)

- `Harness.signal` (`dist/harness/harness.js`) resumes the scheduler and then runs one immediate commit. `SqliteStorage.commit` (`dist/storage/sqlite/storage.js`) writes it in one transaction, and `runtime-js/src/storage.ts` rolls back a failed `COMMIT`. So **an error from `signal` means that the answer was not stored**.
- PiDroid's own `answerRun` calls `harness.resume()` after the signal, which throws once the session has failed: an error after the answer was stored. `signal` has resumed already, so that call goes, and an error of `answerRun` means "not stored" always.
- `deliverSignal` (`dist/signals.js`) answers `duplicate` for a key that holds a value, `closed` for an ended task: delivering twice is safe.
- An error that says the runtime died (`Poisoned`, `HeapExhausted`, `CpuBudgetExceeded`) says nothing about the answer: the ask stays `answered`, and the runtime built next delivers it.

## Decisions

- **`TaskEnded` is a function, `asks::end_tasks`, not an `Event`.** The spec lists it among the events (3.3) and says that it has no decision in it (section 6). Outside `decide`, the split can give it to the kernel as it is.
- **`apply` returns a refusal beside a database error**, as the broker's transactions do, so a handler can word it.
- **A task's next dialog takes the place of one that waits, not of one that was answered.** The run can show its second dialog before Rust has heard that the first was delivered.
- **A dialog shown again while its answer waits for delivery changes nothing:** the answer is to the surface the user saw.
- **An answer whose delivery the runtime's death cut off is accepted.** The user sees no error: it is stored and will arrive, as an approval's.
- **At start, an answer is delivered only to a run or call whose extension is loaded and unchanged.** An outdated one is ended by the sweeps that already do that; one not loaded yet is tried again after the re-test pass and after an extension is turned on.
- **An answer to a review names its card by digest**, checked in the transaction that starts applying or dismisses it.
- **`Kind::recover` returns why the review goes back to waiting**, so the words at a restart are the kind's.
- **The bug report gets `policy/asks.jsonl`** without the two JSON columns: `approvals.delivered` was in it, and this is where it went.
- **`settings:` is not in the code:** no such row exists until pid-h045. `asks::has_task` is the one place to add it.

## Review Focus

- A crash at each point between the answer and the delivery: once, never twice, never lost.
- Two answers at once: one wins, the other is refused.
- A dialog queued behind another: not answerable, shown when its turn comes.
- An answered approval of a call that ended meanwhile: gone, not delivered at the next start.
- A review waiting without a card (from 2.5.0) has no ask, no card and no answer, and still counts, is prepared, and can be withdrawn.
- Restores: no ask without its owner's row, no owner's row that waits without its ask.
- No typed text in a backup or a bug report, free pages included.

---

### Task 1: `asks/`

**Files:** Create `core/pidroid-core/src/asks/mod.rs`. Modify `src/lib.rs`, `src/policy/schema.rs` (the table).

**Interfaces, produced:**
- `Kind { Approval, Dialog, Review }`, `State { Waiting, Answered }`, `New { kind, id, task, conversation, created_ms, surface }`
- `Event { Asked(New), Answered { kind, id, answer }, Reopened { kind, id }, Ended { kind, id } }`
- `Refusal { Gone, AlreadyAnswered, NotShown }`
- `apply(tx, &Event) -> Result<Result<Vec<Change>, Refusal>, PolicyError>`, `end_tasks(tx, &[&str]) -> Result<usize, PolicyError>`, `has_task(task) -> bool`, `dialog_id(task, n)`, `parse_dialog_id(id)`

- [ ] Tests: each event from each state; the wrong kind, a queued dialog and a second answer are refused; a dialog shown again keeps its place, time and answer; the next dialog of a task; `end_tasks` ends every kind; ids of two kinds do not collide.
- [ ] Run, expect a failure; implement; pass.

### Task 2: The migration

**Files:** Modify `src/policy/schema.rs`. Test: there and `tests/backup.rs`.

- [ ] Tests: every row of section 7's table from 2.5.0; a cancelled approval from 2.4.0 becomes `answered`; fresh and migrated schemas are the same; 19 is refused; the release fixtures open and restore.
- [ ] `open_schema` in three steps: batches to 2.5.0's form, the rewrites, `SINCE_2_5_0`.

### Task 3: The kinds on the record

**Files:** Modify `src/broker/{approvals,input,mod}.rs`, `src/ui_runs.rs`, `src/review/{mod,store}.rs`, `src/ext/{review,store}.rs`, `src/export.rs`, `src/export/compose.rs`, `src/ui/export_bug.rs`.

- [ ] Existing suites keep their assertions. New: an answered approval of an ended task is not delivered; the review store's states by join; a restore that keeps the device's reviews brings their asks without the conversation; the backup and the bug report hold no surface or answer.
- [ ] One function cancels approvals (three callers), with a debug assertion that `answer IS NULL` and the ask agree.

### Task 4: The end of a dialog

**Files:** Modify `src/agent.rs`, `runtime-js/src/harness-adapter.ts`. Test: `tests/ui_runs.rs`.

- [ ] Tests: the process ends between answer and delivery, and the next start delivers once; the same with an extension that is re-tested first; an error of the live runtime reopens the dialog and the user gets the error; `Answered`, `Dismissed` and `Lost`; the stored answer holds the component id and the run does not get it.
- [ ] `enum DialogEnd`, `end_dialog`, `deliver_dialogs`.

### Task 5: One answer call

**Files:** Modify `src/ui/app.rs`, `src/ui/review.rs`, `src/ui/api/{mod,approval,types}.rs`, `src/jni/mod.rs`, `ui/lib/**`, tests. Regenerate the bridge.

- [ ] Tests: two or no answers set is `invalid`; an approval's id with a dialog's answer is refused; a review's old digest is refused, for yes and no; the notification's action answers.
- [ ] `App::answer_ask(id, Answer)`; `answer_ask(id, UiAnswer)`; the four calls go.

### Task 6: Check

- [ ] `scripts/pr-checks.sh` on the final commit; the journeys of section 12 and `notify` on an emulator; an upgrade from a 2.5.0 build by hand.
