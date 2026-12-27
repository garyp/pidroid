---
id: pid-64iq
status: closed
deps: []
links: []
created: 2026-12-19T13:06:00Z
type: chore
priority: 2
tags: [flaky, tests, android, release-2-5]
---
# Flaky: the system file picker's Downloads root not found in a journey drive

In the sharded emulator run of 2026-12-19 (commit 455a01b), shard 1 stopped at the `pi_package_import` journey's drive 5 (`sleep 2 ; tap Show roots ; tap Downloads ; sleep 2 ; pick j36-pack.tgz`) with `DRIVE-FAIL 5: no node "Downloads" within 20 s`. The same 20 journeys passed on a rerun right after.

**Where:** the same drive step is in `ui/integration_test/app_test.dart` at three places: line 2323 (`pick j29-skill.zip`), line 3483 (`pick plan.txt`) and line 3752 (`pick j36-pack.tgz`, in `pi_package_import`). Each runs through the drive step of `scripts/emulator-selftest.sh` against Android's DocumentsUI, which prints the `DRIVE-FAIL` line.

**Possible causes:** the roots drawer still animating, or DocumentsUI slow on a fresh emulator.

**Ideas to try if it recurs** (none confirmed): wait longer for the drawer or the Downloads node; open Downloads directly with an intent extra instead of the drawer. Fix all three sites the same way.

## Acceptance Criteria

The three drives find Downloads reliably (for example 20 sharded runs without this failure), or the failure is explained and fixed.

## Notes

**2026-12-27T21:41:14Z**

2026-12-27: most likely a tap on Show roots lost while the picker laid out (the only way 'Downloads' stays absent for 20 s seen on an emulator's picker); inferred, the failure itself was not reproduced. New drive command root <label> taps again; checked on run.cloud with the first tap dropped. Reopen if it recurs.
