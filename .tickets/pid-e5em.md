---
id: pid-e5em
status: open
deps: [pid-xefg]
links: []
created: 2026-12-13T15:15:41Z
type: chore
priority: 3
external-ref: gh-113
tags: [phase-7, core, ui]
---
# Phase 7 review minors: small robustness and copy fixes

From the final review and its re-review:
- M2: reconcile.rs evaluate_kept runs load_tree_verified (about 11 MB read and hashed, may take BASE_LOCK) on a Tokio worker; wrap it in spawn_blocking.
- M6: restart_onto_active sets the global DerivedRegistry and installs skills before restart(); if restart and its revert both fail they describe the failed build.
- M7: write_parked writes src-parked files without fsync before the rename while the notice record is fsynced.
- M8: restoring a backup activates its generation without a card; record it in docs/release/known-limits.md.
- Agent::install_env is pub; gate it to test-hooks.
- After the self-heal retry, a failed second load can show a different message from the error it returns.
- The failed-load screen's go-back copy says 'the button on this screen', which is wrong for in-app switch failures.


## Notes

**2026-12-16T12:06:19Z**

M7 is obsolete: write_parked and src-parked are gone (the first-start replay, pid-2n3p).

**2026-12-26T08:47:45Z**

Owner, 2026-12-26: docs/release/known-limits.md now lists only major or surprising limits. M8 is covered by its 'Restore only backups you trust' entry; nothing more to record.
