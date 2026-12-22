---
id: pid-y6nd
status: closed
deps: []
links: [pid-pdch, pid-voph, pid-t7gy]
created: 2026-12-22T02:11:15Z
type: task
priority: 2
parent: pid-ao7l
tags: [release-ci, tooling, tests]
---
# Run the Rust tests in CI: a fast PR tier and a split full run

PR CI runs no Rust tests, and the Rust sections of scripts/test.sh have never run in Actions. In run 50924580472 (2-vCPU ubuntu-latest, cold cache) the runtime-js build with the release bundler and prefill took 26 min, compiling the test binaries 12 min, and 1336 of 2633 tests ran in 110 min before the 150-min limit: a full pass would take about 3.5 h. The slow tests are pidroid-core's agent-level integration tests (about 20 s each under load); its 465 unit tests take about 15 CPU-minutes.

Owner (2026-12-22): add a fast tier to PR CI, split the full Rust suite across parallel jobs in full.yml, build the core and the tests in steps of their own so a failing test or compile error still saves the cache, and cut build time: no debug info, cache on failure, and no Rolldown bundler test pass in the PR tier. Done in a follow-up PR to #152 so 2.0.0 can ship first.

## Acceptance Criteria

PR CI runs a Rust tier on core changes within its limit; full.yml runs the whole Rust suite (workspace, no-hooks, remote, bundle build, doctests) in parallel jobs and passes; the cargo cache is saved when tests fail.


## Notes

**2026-12-22T06:56:17Z**

Done in PR #155: quick tier on PRs (40 min cold), full suite in four parts (70–100 min each cold), all passing; the release check without a debug control verified on a real release APK (full run 50984677298).
