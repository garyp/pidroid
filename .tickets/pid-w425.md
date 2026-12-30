---
id: pid-w425
status: closed
deps: []
links: [pid-ht9l, pid-hyyl, pid-gci3]
created: 2026-12-29T17:08:44Z
type: chore
priority: 1
tags: [release-2-6, tooling, tests, core]
---
# Catch changes that break full-suite tests before they merge

2.5.0 retrospective. Three merged changes broke pidroid-core tests that neither the PR checks' quick tier nor CI on main runs, found only by chance or by the release suite: device_online (PR 371) failed adversarial_boundary::decoders_never_panic (pid-bt6s); the scheduled-failure name failed the extension registry test (pid-5cd2); the git tool's structured result (PR 376) left two push tests stale (pid-6m73, found in the release suite). Each needed a fix and another round during release preparation. docs/agent-memory/feature-gated-tests.md already warns about the host function case, so a note alone does not work.

Lightest option first (docs/agent-memory/lightest-design.md): add the cheap tests that pin lists (host functions, extension names) to the quick tier, as pid-ht9l did for the source scanners, after measuring their time. For the git case, a changed built-in should run that tool's integration tests. Avoid a hand-kept file-to-test map if possible; say what is given up.

## Acceptance Criteria

A new host function that accepts junk, a new reserved extension name and a changed built-in tool result each fail a check that runs before the merge; the added PR check time is recorded.


## Notes

**2026-12-29T18:21:27Z**

Done: the quick tier runs the pinned-list tests (about 22 test-seconds, 9 s on 4 cores); scripts/pr-checks.sh has a local rust-affected job for changed built-ins and core extensions (not run by CI). The job leaves out the large-repository git tests (pid-pvfa); the release suite runs them. Not covered: a test that reaches a tool another way, and built-ins that no Rust test calls.

**2026-12-29T21:45:34Z**

The local rust-affected job also picks integration modules named after a changed pidroid-core source file: PR 412's ext/proposal.rs change broke ext_propose::large_diff_is_cut_and_cards_are_cached (pid-29bg), which the job had not picked. For PR 412's files it runs 124 tests in about 200 s after the build. Picking whole directories was tried and dropped (427 tests, about 30 min).
