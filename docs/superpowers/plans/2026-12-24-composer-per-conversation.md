# Composer per conversation Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans.

**Goal:** Send, Stop and the composer's draft belong to the conversation on screen (tickets pid-wweb, pid-pviu).

**Architecture:** The UI names the conversation for every submit and stop; Rust no longer guesses one. The shell keeps one
`ComposerState` per conversation (`ui/lib/composer_drafts.dart`) and shows the one of the conversation shown.

**Tech Stack:** Rust core, flutter_rust_bridge 2.13, Flutter.

## Global Constraints
- Drafts last for the session only: no stored format (pid-lk8i adds persistence).
- No new dependencies. Regenerate the bridge; never hand-edit generated files.
- Data written by 2.1.0 still opens (nothing stored changes).

## Decisions
- `api::submit(conversation_id, …)` and `api::stop_turn(conversation_id)` are required strings. `App::submit_composer`
  takes the conversation; root or empty is `invalid`. `App::stop_composer_turn` and its list of running composer
  turns go: Stop is `App::stop_turn` of the one conversation, which also cancels its extension runs.
- `App::submit`/`submit_text` keep targeting the shown conversation (instrumentation and tests use them).
- Button: while this draft's own send is in flight, Stop only (as today). Otherwise Send, with Stop beside it while
  the shown conversation is busy or has live extension runs. A run parked on an approval is busy and takes follow-ups,
  so Send must stay; this is the reading of "Send or Stop follows UiLive.busy" that keeps that.
- While a switch is in flight, Send and Stop are off and Attach is refused; the composer keeps showing the previous draft.
- A draft started with no conversation shown moves to the first conversation shown (or the one the first send
  creates).

## Review Focus
- Switching conversations between tap and submit, or while the model picker is open: the send goes to, and is
  restored into, the conversation tapped in.
- A picker (file, `/` sheet) that returns after a switch must not change another conversation's draft.
- Stop in an idle conversation leaves another conversation's turn running, and the next send there works.
- A failed switch leaves the previous draft intact and usable.
- Text typed before Rust's first push is not lost.

## Tasks
- [ ] Core: failing tests in `core/pidroid-core/tests/conversations.rs` (submit names its conversation while another is
      shown; idle stop in B leaves A running; stop in A stops only A; root/empty refused), then `ui/app.rs`, `app.rs`,
      `ui/api/mod.rs`, regenerate the bridge.
- [ ] UI: failing tests in `ui/test/composer_drafts_test.dart` for each Review Focus line and each acceptance line of
      both tickets, then `composer_drafts.dart`, `composer.dart`, `shell.dart`, `shell_drawer.dart`, `gateway/`.
- [ ] Review, full relevant tests, emulator check, PR.
