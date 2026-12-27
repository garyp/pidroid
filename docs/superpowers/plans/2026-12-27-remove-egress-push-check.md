# Remove the git push check from egress (pid-2qwm)

**Goal:** egress no longer reads git pushes. Only the `git` built-in's gate request asks before a force push or a
remote delete.

**Spec:** the ticket (owner, 2026-12-27: enforced only for code going through the extension), and architecture spec
§7.3.

**Constraints**

- No stored-data change. A saved `marked` grant at `<repository>/force-push` keeps covering the `git` tool's request.
- The `push` request argument, its card, its Settings wording and the refusal of `push` in manifest templates stay;
  pid-nwc3 replaces them.

## Task 1: a saved permission still covers the git tool (test first)

`core/pidroid-core/tests/git_tool.rs` or `tests/broker.rs`: move
`a_lasting_permission_from_2_2_0_still_covers_destructive_pushes` out of `tests/egress_push.rs`, as a gate-level test.
It covers both saved forms: the 2.2.0 card (`covers`) and the 2.3.0 card (`push`). Each is answered Always, then
`broker_check` of the `git` tool's current request returns `allow`.

Add to `tests/egress.rs` (or a small module beside it): a raw ref delete at a host the user allowed reaches the server
with no card. It fails before Task 2.

## Task 2: remove the check

- Delete `egress/push.rs`, `tests/egress_push.rs`, `authorize_push`, `PreparedRequest::git_ancestry` and the header
  stripping.
- Delete what only egress used: `Request::git_push`, the `MAX_PUSH_REFS` re-export, pidroid-core's `sha1` dependency.
- Delete `builtins/git/ancestry.ts`, `PushProof`, the `onPrePush` hook for unforced pushes, and their tests. Keep the
  `onPrePush` hook that checks the ref a forced push or delete resolves to.

## Task 3: text

Spec §7.3, `agent-docs/docs/extensions.md`, `docs/release/known-limits.md`, the `git` built-in's header comment, and
card or Settings wording that claims a rule for every tool.

## Verification

Affected cargo tests, `npm test`, clippy, `scripts/pr-checks.sh`, and on a run.cloud emulator: the `git` tool still
shows its card for a force push.
