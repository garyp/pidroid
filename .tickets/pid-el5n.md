---
id: pid-el5n
status: open
deps: [pid-xefg]
links: []
created: 2026-12-14T03:15:50Z
type: chore
priority: 4
external-ref: gh-113
tags: [phase-7, core, review]
---
# Phase 7 per-task deferred review minors

Per-task review findings deferred during Phase 7 (final review triage; the ledger is gitignored and deleted at phase end, so the list lives here):
- Task 2: first_error order; build_agent block_on in Tokio; tar expect; weak test assertions; ROLLDOWN_VERSION not tied to the pin; CLI chunks/ cleanup; tree.rs either/or assertions; skip() only '1'.
- Task 2a: STACK_BYTES figures from 0.158; one_oxc --offline.
- Task 3: import scan misses multi-line imports; text-regex checks; PIDROID_BUNDLE_BIN silent; --no-checks reachable.
- Task 4: version-string parse; 'resources:' error text; test mirrors pack logic; symlink walk.
- Task 5: BundleError by message prefix; stray-lib allowlist; ChunkReport NUL doc; 512 MiB margin.
- Task 6: pin normalize and anchors (test-only).
- Task 7: child leaks accepted buffers; version byte unchecked core-side; no heap limit on compile; quadratic compile_one.
- Task 8: status hub stuck Building on cancel; key lacks compile-format; 16 MiB frame headroom; a non-retryable failure re-runs Rolldown each foreground; silent test returns; no test for an index naming another key; interface-mismatch reads retryable; protocol errors by text prefix.
- Task 8a: registry test locality; skills install failure only logged; tautologies; catalog guard trusts digest; helper drift; static otherExtensions.
- Task 9: seed never replaces a corrupt entry; seeding one-shot; untested branches; stale doc.
- Task 10: apply doesn't check_path; install doesn't enforce caps; garbage active silent; activate checks only meta.json; flip failure after rename returns Err; list drops unreadable meta; dup hex; FILE_TYPES copy; clear_pending orphan.
- Task 11: from:'new' for an overlay-deleted file; a leftover .edit-* blocks proposals; symlinked drafts root; unbounded empty dirs; control characters in the description.
- Task 12: runSmoke swap refusal; expected_steps ignores dup/extra; 10 s/step vs 60 s wall; untested helpers.
- Tasks 13-14: the card doesn't count 300-character cuts; agent TS under-informs; blocking I/O in the answer closure under a std mutex; _answer catches only UiError; refusal shown twice; a turn can start between when_idle and the parts write lock; offline path vs boot_lock; weak rollback assertion; gateway order comment.
- Task 15: fall-back on the third start; a failed record_ok leaves a stale count; no agent-level tests for the damaged-dir and install paths; pub -> pub(crate); close_parts error after boot counts.
- Task 16: parked reason text on a same-commit hash mismatch; x.deleted name collision; older non-active generations not parked.
- Task 17: ref collision; tree mode fixed 100644; ended-lease test; abort during POST /pulls; author text cut without a marker.
- Task 18: matching-base first start untested; foreign-JS restore error is generic Io; round trip doesn't compare inactive generations; no cap on generation count.
- Task 19-20: own-code.md long line; Durable-resume claim; debug.rs doc; J57 checks only status.
- no_runtime_path_installs cuts at the first cfg(test); known_build() global mutation.
- Charts catalog generator writes to system temp.

