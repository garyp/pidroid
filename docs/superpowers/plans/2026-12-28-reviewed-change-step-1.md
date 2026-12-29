# Reviewed change, step 1 (pid-qabj) Implementation Plan

> **For agentic workers:** use superpowers:executing-plans; tests first, one commit per task.

**Goal:** One review (states, table, card, answer call) in the core, with the extension proposal as its first kind.

**Architecture:** A new core module `review/` owns the `reviews` table, the states and the `Kind` interface, and knows
nothing of extensions. `ext/proposal.rs` implements the kind. The UI draws one `UiReview` whose text Rust writes.

**Spec:** `docs/superpowers/specs/2026-12-28-reviewed-change-design.md` (sections 4.1, 4.2, 5, 7, 10).

## New surface

- **Stored format:** `policy.db` 19: tables `reviews` (replacing `ext_proposals`) and `review_notes` (notes not yet delivered). 18 is taken as 2.5.0's
  (`RELEASE_2_5_0`).
- **UI API:** `UiReview`, `UiReviewSection`, `UiReviewLine`, `UiInbox.reviews`, `answer_review(id, accept)`; replace
  `UiExtensionProposal`, `UiInbox.extensions`, `answer_extension_proposal`.
- **Runtime call (core to its own runtime, not for extensions):** `noteReview(conversationId, requestId, text, line)`: a
  Durable `write` submission of entry kind `pidroid.review-note`. The model reads it on its next turn; it starts no
  turn, and the feed shows the note's line when it has one.
- **Notice kind:** `ReviewWithdrawn {noun, name, version?, reason}`.
- No host function, `pidroid:*` export, manifest key, grant kind or verb. `ext_propose` keeps its name, arguments and
  result: the spec ends it only when a flow moves to `review_propose`, which is step 2's.

Architecture commitments that apply: Rust is the boundary (nothing installs without `answer_review`); OD-35 (core, one
self-contained module); trusted-side design step 0 (one review, so less to move; `review/` owns its table).

## Decisions this plan makes

1. **Stored states** are `preparing`, `waiting`, `applying`. A review ends by its row being deleted; what its
   conversation is told is a `review_notes` row written in the same commit and dropped once delivered.
2. **Resume:** one routine after boot, in the background: each `preparing` row, and each `waiting` row whose tests
   stamp is not this build's, is prepared again from its staged files. `applying` rows return to `waiting`; an installed
   but inactive version they left is removed first, and one installed and active ends the review.
3. **Base:** the digest of every installed version of the name plus which is active. A `waiting` review whose base
   differs is withdrawn with a `ReviewWithdrawn` notice; checked after each store change, at Install and in the resume.
4. **Apply** = run the tests if the stamp is stale, install, activate. A failure removes what it installed and returns
   to `waiting` with the reason. `can_retry` is true for I/O, sandbox-unavailable and retryable build failures only;
   otherwise Install stays off and the assistant gets the reason as a note.
5. **Dismiss** notes `The user dismissed your proposal to install extension <name> <version>. It was not installed.`,
   with the line `You dismissed <name> <version>.` **Install** notes `The user installed extension <name> <version>,
   which you proposed. It is now active.`, with the line `You installed <name> <version>.`, in the commit that ends the
   review, also when the next start finds the install complete. For an update (the card compares with an installed
   version, on or off) every note says `proposal to update extension <name> to <version>`, `Updating … failed` or `The
   user updated …`, and the line reads `You updated <name> to <version>.`
6. **Replaced:** a row reaching `waiting` removes the waiting one of the same item and sets `replaced`. A refused or
   failing newer proposal leaves the older one waiting. `MAX_PENDING` stays, counted over the extension kind.
7. **No notification here.** Extension proposals raise none today, and spec 4.2 makes it a kind of pid-fixt's one
   "waiting on you" item, which is not built. Noted on pid-fixt.
8. **Restore** drops every review, as it drops proposals today.

## Review Focus

- The process dies between install and activate: the next boot shows the card waiting, nothing half installed.
- The user turns off or deletes the extension while its update waits: the card is withdrawn with a notice, never stale.
- A tap on Install for a review that was replaced a moment ago: refused in plain words, the new card stays.
- An update from 2.5.0 with a waiting proposal whose tests now fail: a card with the failures, no Install, not lost.
- A second proposal that fails its tests: the first still waits.

## Tasks

### Task 1: `review/` table and states
**Files:** create `core/pidroid-core/src/review/{mod.rs,store.rs}`; modify `policy/schema.rs`, `export.rs`,
`export/compose.rs`.
**Produces:** `ReviewStore::{begin(NewReview) -> id, ready(id, card_json, base), refuse(id), list() -> Vec<Review>,
get(id), start_apply(id) -> Review, fail(id, reason, retry), installed(id), dismiss(id) -> Option<Note>,
withdraw(id), pending_notes(), note_delivered(id), subscribe()}`; `Review {id, kind, item, state, card_json,
base, reason, retry, replaced, anchor, created_ms}`; `enum ReviewState`.
**Tests:** `ready_replaces_the_waiting_one_and_says_so`, `refused_prepare_keeps_the_older`,
`start_apply_takes_only_a_waiting_review`, `fail_returns_to_waiting_with_reason`,
`migrates_2_5_0_proposals_to_preparing_with_anchor`, restore keeps no review.

### Task 2: the extension kind
**Files:** create `review/kind.rs`; modify `ext/proposal.rs`, `ext/store.rs` (staging by review id, install from a
review), `app.rs`/`agent.rs` wiring.
**Produces:** `trait Kind { async fn prepare(&self, review) -> Result<Prepared, Refusal>; fn describe(&self, review)
-> CardParts; async fn apply(&self, review) -> Result<(), Failure{reason, retry}>; fn base(&self, item) -> String }`.
**Tests:** `tests/ext_propose.rs` moved to the review calls; add the five Review Focus cases, activation failure
returns to waiting with nothing installed, base change withdraws with a notice.

### Task 3: telling the assistant
**Files:** `runtime-js/src/harness-adapter.ts`, `entry.ts`, `agent.rs`.
**Tests:** vitest: the write starts no turn and the next request holds the text once; Rust: dismiss delivers it, and a
dismiss before a restart delivers it after.

### Task 4: one card
**Files:** `ui/api/{types.rs,mod.rs}`, `ui/app.rs`, `ui/lib/trusted/review_card.dart` (replaces
`extension_card.dart`), `conversation/{overlay,conversation_page}.dart`, Inbox, gateways, generated bridge.
In the conversation, a card taller than the feed first shows from its title and is held there while the reply arrives
under it, until the user returns to the newest end or answers (`FeedScrollController.reveal`,
`ui/test/review_card_in_chat_test.dart`).
**Tests:** `ui/test/review_card_test.dart` from the extension card's tests; plus reason with "Try again", reason
without it (Install off), "replaces the earlier proposal", applying shows "Installing…" with both buttons off.
Button labels: Install and Dismiss.

### Task 5: checks
`scripts/pr-checks.sh`; run.cloud emulator: install, update, dismiss then ask the assistant, upgrade from 2.5.0 debug
build with a waiting proposal; screenshots for the product manager.
