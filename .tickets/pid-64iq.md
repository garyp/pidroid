---
id: pid-64iq
status: open
deps: []
links: []
created: 2026-12-19T13:06:00Z
type: chore
priority: 2
tags: [flaky, tests, android]
---
# Flaky: the system file picker's Downloads root not found in a journey drive

In the sharded emulator run of 2026-12-19 (Phase 8 phase end, commit 455a01b), shard 1 stopped at pi_package_import's drive 5 (`sleep 2 ; tap Show roots ; tap Downloads ; sleep 2 ; pick j36-pack.tgz`): DRIVE-FAIL 5: no node "Downloads" within 20 s. The same 20 journeys passed on a rerun right after. The drive is in ui/integration_test/app_test.dart (pi_package_import) and runs through scripts/emulator-selftest.sh's drive step against Android's DocumentsUI. Possible causes: the roots drawer still animating, or DocumentsUI slow on a fresh emulator. If it recurs, wait for the drawer (or the Downloads node) longer, or open Downloads by its intent extra rather than through the drawer.

## Acceptance Criteria

The drive finds Downloads reliably, or the failure is explained and fixed

