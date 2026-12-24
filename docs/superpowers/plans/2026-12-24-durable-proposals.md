# Durable Proposals Implementation Plan

> **For agentic workers:** use superpowers:executing-plans (or subagent-driven-development) task by task, tests first,
> with a code review of each pull request.

**Goal:** A proposal the user can answer, or has approved, survives the process and the agent being closed
(pid-prqv, pid-m6u3); then show extension proposals in their conversation (pid-cq8t).

**Cause of pid-prqv (to confirm with the tests of task 1):** `SourceProposals` is a field of the agent's `Settings`.
`App` closes the agent when it only waits on the user and no UI is attached (`core/pidroid-core/src/app.rs`, "Waiting
on the user"), and Android may kill an idle process. Either drops the card with no trace.

**Spec:** tickets `pid-prqv`, `pid-m6u3`, `pid-cq8t`; `AGENTS.md` "Data compatibility" and owner decision 35.

## Global constraints

- `policy.db` only, never `harness.db`. One bump, 13 → 14, shared with pid-cq8t and pid-lk8i. 2.0.0 (10) and 2.1.0 (13)
  both migrate.
- Persist before showing. Recovery never reads the working copy.
- A restore never brings a proposal or an approval in from an archive; a selective restore that leaves Extensions
  alone keeps the device's own.
- Reconcile runs before proposals are recovered.
- Share only the lifecycle (stage, publish, answer, recover). No generic proposal framework.

## Design

**Source proposals.** Table `source_proposals`, at most one row: `seq`, `state` (`evaluating`, `waiting`,
`approved`), `description`, `commit_id`, `digest`, `based_on`, `base_commit`, `messages_json`, `outside_src`,
`card_json`. `jsbuild/proposal_store.rs` owns the SQL; `SourceProposals` writes through it on stage, publish, answer
and the end of an install.

The overlay is not stored: recovery rebuilds it with `commit_overlay` from Rust's own object store (`store_dir`) for
the pinned commit and refuses it unless its digest matches the stored one. The candidate's bytecode is not stored
either: an approved proposal, or an unfinished evaluation, is evaluated again from the pinned overlay. This differs
from the ticket's note ("keep large build output in files"): the input is pinned and verified, so a rebuild gives the
same program without a second set of files to verify, sweep and keep out of backups. The stored card is what the user
sees and approved. `Pending::report` and `Approved::report` become `Option`.

On recovery: base commit or active generation changed → drop the row and file a notice, unless the active generation
already is this proposal (installed just before the process died: drop silently).

**Skill proposals.** Table `skill_proposals`: `id`, `name` (unique), `view_json`, `files` (the snapshot), `digest`,
`replaces`, `created_ms`. Loaded when `Skills` opens; a snapshot whose digest differs is dropped.

**Extension proposals** are already in `ext_proposals`; add a restart test only. pid-cq8t adds the conversation and
call to the stored card JSON (optional fields, so no column).

## Tasks (pull request 1: pid-prqv, pid-m6u3)

- [ ] 1. Failing tests in `tests/source_card.rs`: a pending card survives a restart and is answered; it survives the
  close for waiting on the user.
- [ ] 2. Schema 14 and its migration from 13 and 10 (`policy/schema.rs`, with tests for both), restore handling
  (`export.rs`, `export/compose.rs`, with their row tests).
- [ ] 3. `jsbuild/proposal_store.rs` and write-through in `SourceProposals`; recovery after reconcile in
  `Agent::start`. Tests: recovery from `evaluating`, `waiting`, `approved`; stale base drops with a notice; a changed
  digest is refused; a rejected card stays gone.
- [ ] 4. Skill proposals through `skill_proposals`. Tests: survives restart, add after restart, replaced by name.
- [ ] 5. Restart test for extension proposals.
- [ ] 6. Emulator: propose, force-stop, reopen, install.

## Pull request 2: pid-cq8t

Anchor in the extension card (conversation id and tool call id, taken by Rust from the call's lease), a UI API field,
and the card under its tool row in `conversation_page.dart`, the way pending approvals show.

## Pull request 3: pid-gykd (independent)

`reconcile-deferred.json` counts attempts; after 3 the generation is parked with a notice and the edits are kept.
Install clears the record. A "Checking your edits" `js_status` phase, and a Settings badge.

## Review focus

Process death between each write and its effect; a restore while a proposal is pending; a proposal replaced while its
candidate builds; an APK update with a pending proposal; a corrupt row (never a failed start).
