# Drafts Across Restarts Implementation Plan

> **For agentic workers:** use superpowers:executing-plans, tests first, with a code review.

**Goal:** Each conversation's composer draft survives the app being killed (pid-lk8i), and a refused slash command
keeps the typed text (pid-ogbf).

**Spec:** tickets `pid-lk8i`, `pid-ogbf`; `AGENTS.md` "Data compatibility". Builds on per-conversation drafts
(`2026-12-24-composer-per-conversation.md`) and durable proposals (`2026-12-24-durable-proposals.md`).

## Global constraints

- Rust stores drafts, in `policy.db` (the runtime cannot reach it). Not Dart, not SharedPreferences.
- Schema 15, inside the one migration from 2.1.0 (`SINCE_2_1_0`). 2.0.0 and 2.1.0 both migrate.
- Backups hold no drafts. A restore keeps this device's drafts only when it leaves Conversations alone, since a draft
  belongs to a conversation id of the database it was written against.
- A missing attachment file is dropped on load; the rest of the draft loads.
- Keep `shell.dart` changes small.

## Design

- `ui/drafts.rs`: table `composer_drafts` (conversation, text, attachments_json, skill, template, template_hint). An
  empty draft deletes its row. `App::composer_draft` / `App::set_composer_draft`; with no agent running, the data
  directory's policy store is opened as the model budget does.
- `ui/lib/composer_drafts.dart` owns persistence: it loads a conversation's draft when first asked for and writes on
  each change, one write at a time per draft with the latest value next, so no timer or lifecycle flush is needed.
  What the user typed before the load returns wins.
- The draft written while no conversation is shown is not stored until a conversation takes it over.
- A send clears the stored draft at the tap: showing already sent text again after a restart is worse than losing text
  in the moment before admission.
- Refused command: `onCommand` throws; the composer puts the text back into the draft it came from unless that field
  has text again.

## Tasks

- [ ] 1. Schema 15: `policy/schema.rs` (migration tests), restore row tests in `export/compose.rs`.
- [ ] 2. `ui/drafts.rs` and API, `tests/drafts.rs` (round trip after reopening, missing file dropped, empty removes,
  bad id refused, backup holds none). `export.rs` deletes drafts from the exported snapshot and on restore.
- [ ] 3. Dart: tests in `ui/test/composer_drafts_test.dart`, then gateway, `composer_drafts.dart`, `shell.dart`.
- [ ] 4. Refused command: widget tests, then `composer.dart`, `shell.dart`.
- [ ] 5. Review, relevant test suites, emulator check, PR.

## Review focus

Typing before the stored draft arrives; two writes finishing out of order; process death right after a change; a
restored or migrated database; a corrupt row (never a failed start or a blocked composer).
