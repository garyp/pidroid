# Own-code proposals on the shared review (pid-c5au) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or
> superpowers:executing-plans to implement this plan task by task. Steps use checkboxes (`- [ ]`).

**Goal:** `propose_source_change` uses the shared review: the `reviews` and `asks` tables, the one review card, the
one answer path, the notification. The build and start-up check, watchdog, fallback and set-aside handling do not
change.

**Architecture:** `jsbuild::SourceProposals` stays the own-code kind: its in-memory slot, the agent's
`install_when_approved` loop and `proposal_recovery` keep their behaviour. What changes is where it is stored
(`reviews` rows and asks instead of `source_proposals`), how its card is drawn (`UiReview`) and how it is answered
(`answer_ask`). The shared lifecycle (`review/`) learns nothing about own code.

**Tech Stack:** Rust (rusqlite, gix), flutter_rust_bridge, Flutter.

**Specs:**
- `docs/superpowers/specs/2026-12-28-reviewed-change-design.md` (sections 4.1, 4.2, 5), as amended by
  `docs/superpowers/specs/2026-12-28-reviewed-change-design.md` (amendment "limits follow owner decision
  40", items 1, 3, 6, 7, 8; it is newer than the copy in the repository)
- `docs/superpowers/specs/2026-12-29-review-without-a-folder.md` (does not change the own-code kind)
- `docs/superpowers/specs/2026-12-29-waiting-on-you-design.md` (part 3: the asks table and `answer_ask`)
- Fresh review of the amendment, findings 1 to 4: `architecture/review-2.6.0/limits-amendment-fresh-review.md`

## Before starting

- [ ] pid-fixt parts 2 and 3 are on `main`. This plan names their shapes from the spec (`asks::apply`,
      `asks::Event`, `reviews.preparing`, `answer_ask`, `UiAnswer`, `UiInbox.asks`, `review_alerts`). Read the merged
      code first and use its names. If part 4 is not merged, `UiInbox.reviews` stands where this plan says
      `UiInbox.asks`.
- [ ] Check whether pid-vzsn step 1 is merged (`core/pidroid-core/src/review/diff.rs`). It decides Task 3, step 4.
- [ ] Send the software architect this plan before building (AGENTS.md, "Architecture").

## Stored state: no new column or table

Own code needs nothing beyond part 3's schema.

| `reviews` column | Own-code content |
|---|---|
| `id` | 16 random hex digits, made at stage; also `SourceCard.id` |
| `kind`, `item` | `source`, `source` (one slot) |
| `version` | the proposed commit, 40 hex |
| `digest` | the overlay digest, hex |
| `base` | `<base commit> <active generation, or ->` |
| `card_json` | while preparing: `{description, messages, outside_src}`; afterwards the `SourceCard` |
| `preparing` | the candidate is being built and tested |
| `stamp`, `reason`, `retry`, `blocked`, `attempts` | unused (defaults) |

The snapshot's identity is `version`, `base` (both halves) and `digest`. The files stay in `js/git`, are read back and
are checked by digest (`proposal_recovery::read_back`). There is no second store.

| Today's state | Stored as |
|---|---|
| evaluating | `preparing`, no ask |
| waiting | ask `waiting` |
| approved | ask `answered` |

A 2.5.0 row is migrated to a review with `base = '2.5.0'` and no ask, only so that start-up can withdraw it. The
marker is a value of `base`, not a column.

## Decisions this plan makes

Items 1 to 3 differ from a literal reading of the shared design; the architect answers them with the plan.

1. **A failed install ends the review** with today's `SourceInstallFailed` notice. It does not return to waiting with
   "Try again" (design 4.1): a version that did not start is retried in Settings, and after any other failure the
   card's diff may be stale.
2. **A newer proposal removes the old card when it is staged**, as today, not when the new one is ready. The new
   card says it replaced an earlier one. So there is never an old card to approve while a new one is being checked.
3. **The card digest is SHA-256 of the stored `card_json`**, which holds both sides of the diff (or their digest, with
   pid-vzsn). It covers every rebuild, of any kind.
4. **The one resume function of this kind is `proposal_recovery::recover`** with the agent's loop: killed while
   evaluated is evaluated again; killed after Install is rebuilt and installed. `review::resume` and the asks
   start-up sweep leave `source` rows alone (a no-op match arm, no `Kind` impl).
5. **Own code is not applied by `review::carry_out`.** The answer moves the ask to `answered`; the loop that already
   waits for idle installs it and ends the review. The answer call must not hold the agent slot while the install
   waits.
6. **Dismiss tells the proposing conversation** (design requirement 3), through `review_notes`.
7. **Today's caps stay** (`overlay.rs` `MAX_FILES`, `MAX_FILE_BYTES`, `MAX_TOTAL_BYTES`; `ImportCaps`; the walk
   caps; the card's diff caps unless pid-vzsn replaced them).

## New surface

- **Stored format:** `policy.db` version 21: `source_proposals` removed; `reviews` rows of kind `source`. (If 2.6.0
  is tagged before this merges, leave the released batch alone and add `SINCE_2_6_0`.)
- **UI API:** `UiReview.card_digest`; `UiAnswer.review` becomes `Option<UiReviewAnswer { accept, card_digest }>`;
  `UiSourceProposal`, `UiSourceFile`, `UiSmokeStep`, `UiInbox.source`, `answer_source_proposal` removed.
- **Built-in host call:** `source_propose` takes `toolCallId`, as `ext_propose` does.
- No host function, `pidroid:*` export, manifest key, permission, grant kind or notice kind.

## Global Constraints

- TDD. Focused tests while working; `scripts/pr-checks.sh` on the final commit.
- Commitments: Rust is the boundary (only `answer_ask` approves); OD-34 (works offline); OD-35 (the shared lifecycle
  knows no kind); updates keep data (the 2.5.0 rows).
- No new dependency. Comments describe the code as it is (AGENTS.md, "Code comments").
- Commit by path. Never format generated code.
- `tests/source_install.rs` stays unchanged unless a signature it calls changes: it pins install, watchdog, fallback
  and set-aside behaviour.

## Review Focus

- The process dies after the answer is stored and before the generation is written: it installs once, at next start.
- The process dies after the generation is written and before the row goes: no notice, no second install.
- A partial restore that replaces Extensions never leaves this device's approval beside the backup's generations.
- A tap on an old card (replaced, or rebuilt after a restart) is refused in words and changes nothing.
- A proposal while one is approved or installing is refused (`APPROVAL_WAITING`).
- A rollback in Settings while a card waits: the card is withdrawn, not left with a stale diff.

---

### Task 1: Store own-code proposals as reviews

**Files:**
- Modify: `core/pidroid-core/src/jsbuild/proposal_store.rs`, `jsbuild/proposal.rs`, `jsbuild/card.rs`,
  `review/store.rs`, `policy/schema.rs`
- Test: `core/pidroid-core/tests/source_card.rs`, unit tests in `proposal.rs`

**Interfaces:**
- Consumes: `review::{begin, ready, delete, get, all, New, Origin}`, `asks::{apply, Event, Kind::Review}`.
- Produces: `ProposalStore::{stage(id, staged, origin), show(card), approve(), remove(), remove_waiting(),
  remove_approved(id), load()}` with `Row`, `State { Evaluating, Waiting, Approved }` unchanged plus `Row.id` and
  `Row.legacy: bool`; `card::card(.., id: &str)` in place of the random id it makes; `StagedSource.id: String`,
  `StagedSource.origin: Origin`.

- [ ] **Step 1: Failing tests.** In `tests/source_card.rs` replace the SQL on `source_proposals` with SQL on
      `reviews` and `asks` through two helpers, then add:

```rust
/// The own-code review's (preparing, ask state), if there is one.
fn stored(dir: &Path) -> Option<(bool, Option<String>)>;

// in propose_waits_for_the_candidate_then_shows_the_card_and_records_the_answer:
//   while the candidate builds: Some((true, None))
//   card shown:                 Some((false, Some("waiting")))
//   after Install, before idle: Some((false, Some("answered")))
//   installed:                  None
```

      The existing tests `a_proposal_cut_off_while_evaluating_...`, `an_approved_change_installs_after_a_restart` and
      `a_stored_proposal_that_no_longer_matches_...` keep their assertions; only their SQL changes (`evaluating`:
      `UPDATE reviews SET preparing = 1, card_json = '<pre-card record>'` and delete the ask; `approved`:
      `UPDATE asks SET state = 'answered' WHERE kind = 'review'`; mismatch: `digest`, `base`, `card_json`).
- [ ] **Step 2:** `cargo nextest run -p pidroid-core --test source_card`. Expected: FAIL, no `reviews` row.
- [ ] **Step 3: Implement.** `ProposalStore` keeps its interface and writes through `review::store` and `asks` in one
      transaction each. Add to `review/store.rs` what it lacks, and nothing kind-specific:

```rust
/// Marks review `id` as having taken the place of an earlier one.
pub fn replaced(tx: &Transaction<'_>, id: &str) -> Result<(), PolicyError>;
```

      | Call | Writes |
      |---|---|
      | `stage` | delete the earlier `source` review and `Ended`; `begin` with the pre-card record in `card_json`; `replaced` if the earlier one had a card |
      | `show` | `review::ready` (clears `preparing`), then `Event::Asked` with the origin's conversation |
      | `approve` | `Event::Answered`, `answer: None` |
      | `remove`, `remove_approved` | delete the row and `Event::Ended` |

      `load` maps (`preparing`, ask) to `State` as in the table above, sets `legacy` when `base == "2.5.0"`, and
      returns `PolicyError::Corrupt` for an unreadable record or a waiting row without a card. A `legacy` row is
      returned before any of those checks.

      `begin` takes `card_json` only if `New` gets it: add `card_json: Option<&'a str>` to `review::New` (extension
      passes `None`), and check that no reader of a preparing row parses it as a card (`ui/app.rs` `review_view`
      returns early on preparing).
- [ ] **Step 4:** In `proposal.rs`, `prepare` makes the id and the origin (conversation from the call's lease and
      `toolCallId`, cut to `MAX_UI_ID`, as `ext/proposal.rs` `read` does; move that into a shared function rather
      than copying it). `ProposeArgs` gains `toolCallId`; `runtime-js/src/core/source-edit/index.ts` passes
      `toolCallId: api.callId`.
- [ ] **Step 5:** In `policy/schema.rs` leave `SINCE_2_1_0` untouched, set `VERSION = 21` and append to
      `SINCE_2_5_0` (adjust the column list to part 3's `reviews`):

```sql
    -- An own-code proposal of an earlier release: start-up withdraws it (crate::jsbuild::proposal_recovery).
    INSERT INTO reviews(id, kind, item, preparing, version, digest, base, created_ms)
        SELECT 'source-2.5.0', 'source', 'source', 0, commit_id, digest, '2.5.0', 0 FROM source_proposals;
    DROP TABLE source_proposals;
```

- [ ] **Step 6:** `cargo nextest run -p pidroid-core -E 'binary(source_card) | binary(source_edit) |
      binary(source_install) | test(review::) | test(schema::)'`. Expected: PASS.
- [ ] **Step 7:** Commit: `Store own-code proposals as reviews (pid-c5au)`.

### Task 2: Upgrade from 2.5.0, and restore

**Files:**
- Modify: `jsbuild/proposal_recovery.rs`, `export.rs` (the `DELETE FROM source_proposals` goes; `reviews` is already
  deleted), `export/compose.rs`
- Test: `policy/schema.rs` tests, `tests/source_card.rs`, `export/compose.rs` tests

**Interfaces:** Consumes `Row.legacy`. Produces no new call.

- [ ] **Step 1: Failing tests.** In `schema.rs`, add a `source_proposals` row to the `release_2_5_0` fixture for each
      state (`evaluating`, `waiting`, `approved`; one database each, the table holds one row) and assert one `reviews`
      row, `base = '2.5.0'`, no ask. In `source_card.rs`:

```rust
// For state in [evaluating, waiting, approved]: a 2.5.0 row that is not installed.
//   After start: no card, no row, one SourceProposalDropped notice with CHANGED, nothing installed.
// For the same three states: the active generation's snapshot_digest is the row's digest.
//   After start: no card, no row, no notice.
```

- [ ] **Step 2:** Run them. Expected: FAIL.
- [ ] **Step 3: Implement** in `recover`, before the base comparison:

```rust
let installed = |digest: &str| {
    GenerationStore::peek_or_empty(root).list().iter().any(|g| g.meta.snapshot_digest == digest)
};
if row.legacy {
    return drop_stored((!installed(&row.digest)).then_some(CHANGED));
}
```

      Any generation counts, not only the active one: after an update the installed change may have been carried over
      and another generation be active. An `approved` legacy row never reaches `restore`, so it can never become a
      card or an install.
- [ ] **Step 4: Failing compose test.** Seed both databases with a `source` review and its ask (in place of
      `source_proposals`) and assert the own-code rows come from the same side as `extensions`, for every part set
      the existing tests use, including an `answered` one and `base_is_backup` (conversation NULL).
- [ ] **Step 5:** In `compose.rs` change the reviews filter to `kind IN ('extension', 'source')` (and the asks filter
      part 3 added to match), drop the `source_proposals` take and query, and remove it from the fixtures. So an
      approval never sits beside generations of the other side, which could reuse its generation's number.
- [ ] **Step 6:** `cargo nextest run -p pidroid-core -E 'test(compose) | test(schema::) | binary(export) |
      binary(backup) | binary(source_card)'`. Expected: PASS.
- [ ] **Step 7:** Commit: `Withdraw 2.5.0 own-code proposals and restore them with Extensions (pid-c5au)`.

### Task 3: One card, one answer, one notification

**Files:**
- Modify: `ui/review.rs`, `ui/app.rs`, `ui/api/types.rs`, `ui/api/mod.rs`, `ui/inbox.rs`, `agent.rs`, generated
  bridge files
- Test: `ui/review.rs` and `ui/inbox.rs` unit tests, `tests/source_card.rs`, `tests/ui_inbox.rs`

**Interfaces:**
- Produces: `ui::review::source_card(review: &Review, card: SourceCard, secrets: Vec<Vec<String>>) -> UiReview`;
  `UiReview.card_digest: String`; `UiReviewAnswer { accept: bool, card_digest: String }`;
  `Agent::answer_source_proposal(id, install)` unchanged.

- [ ] **Step 1: Failing tests.**

```rust
// ui/review.rs: source_card gives kind "source", asks "PiDroid asks", title "Change PiDroid itself?",
//   says_label "The assistant says", accept_label "Install", and every string of today's card:
//   the left-out warning and the earlier change (framed), "Commit <12>", messages (framed), the file lines,
//   the outside-src sentence, providers, secrets, "Build: passed", each smoke step,
//   "Applies when the agent is idle"; diff and diff_truncated equal today's lines and count.
// tests/source_card.rs:
//   answer_with_an_outdated_card_digest_is_refused: CHANGED, card stays, ask stays waiting
//   a_replaced_card_cannot_be_answered: "That proposal was already answered or replaced."
//   dismiss_tells_the_conversation: the note's text and line reach the feed once
//   a_rollback_withdraws_a_waiting_card: set_js_generation, then no card and one SourceProposalDropped
// ui/inbox.rs: a source review's alert is title "PiDroid asks for your review", text "PiDroid's own code",
//   channel "reviews", route "inbox", no actions, nothing from the card.
```

- [ ] **Step 2:** Run them. Expected: FAIL.
- [ ] **Step 3: Implement.** `source_card` moves the text of `ui/lib/trusted/source_card.dart` (`_fileLine` and the
      fixed sentences) into Rust, word for word. The left-out warning is a `strong` line. `review_view` and the alert
      words match on `review.kind`. The Inbox list takes `source` reviews from `ProposalStore`, sorted with the
      others by `created_ms`; the extension card cache stays extension-only. `answer_ask`'s review arm reads the row,
      refuses a `card_digest` that differs (CHANGED, for both kinds), then by kind: `extension` as today; `source`
      calls `agent.answer_source_proposal` (accept) or dismisses:

```text
note: "The user dismissed your proposed change to PiDroid's code. It was not installed."
line: "You dismissed the change to PiDroid's code."
```

      After a generation switch from Settings (`set_js_generation`, `retry_js_generation`), a waiting card that is no
      longer `is_current_on_disk` is removed with the `CHANGED` notice.
- [ ] **Step 4 (only if pid-vzsn step 1 is merged):** `UiReview` has `preview`, `diff_rows`, `diff_digest` and
      `diff_unreadable` in place of `diff` and `diff_truncated`. Fill them as the extension card does, with the two
      sides of a `source` review: old = `src/` of `load_effective(root).tree`, new = `src/` of the staged overlay
      applied to the base tree. `diff_summary`/`diff_files`/`diff_chunk` resolve them the same way for
      `kind == "review"`. Test: a 5,000-line source change pages to its last line, and a stale digest is refused.
      If pid-vzsn step 2 has already added `source_proposal` paging, move it to `review` and remove that kind.
- [ ] **Step 5:** Regenerate the bridge with the pinned codegen.
      `cargo nextest run -p pidroid-core -E 'test(ui::review) | test(ui::inbox) | binary(source_card) |
      binary(ui_inbox)'`. Expected: PASS.
- [ ] **Step 6:** Commit: `Show and answer own-code proposals as reviews (pid-c5au)`.

### Task 4: Flutter

**Files:**
- Delete: `ui/lib/trusted/source_card.dart`, `ui/test/source_card_test.dart`
- Modify: `ui/lib/trusted/review_card.dart`, `ui/lib/inbox/inbox_page.dart`, `ui/lib/inbox/inbox_waiting.dart`,
  `ui/lib/conversation/overlay.dart`, `ui/lib/gateway/gateway.dart`, `rust_gateway.dart`,
  `ui/test/{review_card_test.dart,review_card_in_chat_test.dart,inbox_test.dart,chat_fixtures.dart}`,
  `ui/integration_test/app_test.dart`

- [ ] **Step 1: Failing widget tests.** Port `source_card_test.dart`'s cases to `review_card_test.dart` with a
      `UiReview` fixture of kind `source` (armed buttons, double tap, second tap for a cut diff, overlay shield,
      right-to-left text stays in order). Add: the card shows under its `propose_source_change` row, also from
      codemode; Install sends the card's `cardDigest`.
- [ ] **Step 2:** `flutter test test/review_card_test.dart test/review_card_in_chat_test.dart`. Expected: FAIL.
- [ ] **Step 3: Implement.** In `overlay.dart`:

```dart
'propose_extension' || 'propose_source_change' => p.callId == tool.callId,
```

      Remove the source slot from the Inbox page and its count; `ReviewCard` sends
      `UiAnswer(review: UiReviewAnswer(accept: accept, cardDigest: review.cardDigest))`.
- [ ] **Step 4:** In `app_test.dart` change selectors only: `find.byType(SourceCard)` becomes the `ReviewCard` whose
      review has kind `source`; `_inbox?.source` becomes a search of `_inbox.asks`; the `SourceCard` case of
      `_cardLine` goes. Journey steps and assertions do not change.
- [ ] **Step 5:** `flutter test`. Expected: PASS.
- [ ] **Step 6:** Commit: `Draw own-code proposals on the review card (pid-c5au)`.

### Task 5: Emulator, review, merge

- [ ] Run the own-code journeys on a run.cloud emulator (`edit_builtin`, `broken_edit`, `looping_edit_watchdog`, the
      set-aside ones that use `sourceLoopInstall`, and `review_from_notification`); see
      `docs/agent-memory/journey-subsets.md`. All pass with the selector changes of Task 4 alone.
- [ ] By hand on the emulator: a waiting own-code card in the Inbox and the conversation, its notification, Dismiss.
- [ ] Code review by a fresh agent; fix what it finds. Screenshots to the product manager
      (`docs/agent-memory/acceptance-requests.md`).
- [ ] `scripts/pr-checks.sh` on the final commit. PR with a "New surface" heading for the architect. Update
      `docs/architecture.md` or `runtime-js` own-code docs only if they name the removed card. Close pid-c5au in the
      same commit that finishes it.

## Not in this work

- Streaming own code's overlays and diffs, and removing its caps (ticket).
- Pruning what a failed proposal leaves in `js/git` (pid-im2s).
- Moving the retry driver out of `agent.rs` (pid-ef0m).

## Deviations, as built

- pid-fixt part 3 was merged: `UiReview.card_digest`, `UiReviewAnswer`, `answer_ask` and `UiInbox.reviews` already
  existed, so Task 3 adds only the own-code kind to them.
- pid-vzsn step 1 (paged diffs) was merged, so the own-code card is the extension card's shape there too:
  `SourceCard` holds `preview`, `diff_rows`, `diff_digest` and `diff_unreadable`, and `diff_summary`, `diff_files`
  and `diff_chunk` serve it. A spool that is gone is made again from the staged commit and the installed source; one
  that then differs withdraws the card. The spool is removed when the review ends.
- `review::New` gained `base` as well as `card_json`, so a preparing row names its base.
- The Inbox takes the own-code card from the proposal's slot and its `reviews` row (`SourceProposals::waiting_review`),
  not from a list read from the store, so it shows only a card that can be answered. `answer_ask` dispatches on it; no
  `Kind` implementation and no resume arm: `proposal_recovery` resumes this kind.
- `ProposalStore` has no `remove_waiting`; it has `dismiss`, which leaves the note in the same commit.
- `UiProviderCard` is removed from the UI API with the source types, its only users.
- The review card gained one behaviour of the source card: a refusal that arrives after the card is gone shows as a
  snack bar. The card's labels are the review card's (**Dismiss**, `Source changes`).
- `source_propose` takes `toolCallId`. `INTERFACE_VERSION` is 13, which `main` had already bumped to by the time this
  landed, so there is no bump of its own.
- The installed source can be switched while a candidate is evaluated, so `SourceProposals::publish` checks it again
  and drops a proposal made on source that no longer runs.
- The review card shows every refusal of an own-code install in a snack bar too: Rust drops the card with it.
