---
id: pid-p2rl
status: closed
deps: []
links: []
created: 2026-12-27T12:52:40Z
type: bug
priority: 2
tags: [core, tests, flaky, release-2-5]
---
# Integration test cut_off_replay_reruns fails intermittently

source_install::cut_off_replay_reruns fails at core/pidroid-core/tests/source_install.rs:1286: after env.store.fail_next_install_before_flip(), reconcile_with(&env) returns Ok where the test expects the simulated crash's error.

Seen 2026-12-27 in a cloud container with cargo nextest (a process per test): 12 of 12 runs on origin/main 7a143da0, and 2 of 4 runs on the branch for pid-xr3w, once in the full integration run and once run nearly alone. So it is not only a shared-process problem (pid-u32i). The cause is not known: check whether the reconciliation ends before it installs. CI's PR checks run the quick tier, which leaves this test out.

## Acceptance Criteria

The test passes in 20 runs in a row, with the cause recorded.


## Notes

**2026-12-27T21:41:14Z**

2026-12-27 cause: cargo nextest -p pidroid-core does not build pidroid-runtime, so the generation's check does not run and reconcile returns Ok. Reproduced by removing the binary; 40 runs passed with it built. The test setup now says which binary is missing.
