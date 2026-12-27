---
id: pid-j4o5
status: closed
deps: []
links: []
created: 2026-12-27T02:14:10Z
type: bug
priority: 2
tags: [tests, tooling, release-2-4]
---
# Selftest harness kills the journeys run.cloud starts on install, then reruns them on the same data

A test harness bug, not an app bug. run.cloud opens the app when `android create --install-asset` installs it, and the UI test APK starts its journeys at once. `scripts/emulator-selftest.sh` then kills the app before its own launch (`terminate-app` in `start_github_mock`, or `permissions reset calendar`) and relaunches it on the same data, so the journeys run again over what the cut-off run left behind.

Seen on c58cf475 (2.3.0 release checks, 2026-12-27): `approval_always_and_revoke` in ui/integration_test/app_test.dart is first in shard 2, so it gets cut off. The rerun then sees either the saved "Always" grant (failure 1: no approval card within 20 s) or the still-pending card (failure 2: drawer badge 2, not 1). Logs are in the project folder, release-2.3.0/logs (shard-2.out, ui.log, ui-s2r.log).

Fix options:
- A debug-only deep link that calls `clearApplicationUserData()`, opened before the script's launch (set the mock GitHub port after it).
- The UI test waits for a go flag set by the script.

## Acceptance Criteria

No journey runs before the script's own launch, or the script's launch starts from clean app data; the mock GitHub port is still set for `share_own_change`.

## Notes

**2026-12-27: root cause.** Both failures were reproduced on emulators (6 runs, the stored c58cf475 APKs) and come from the run that starts on install being killed and repeated on the same data. Each write filed exactly one approval, so no write asks twice or escapes "Always". The slow core start (home_ms=24636) was not real.

**2026-12-27T11:02:23Z**

Product ranking, 2026-12-27 (2.3.0 retrospective): in 2.4.0. P2, with pid-er1p, before the 2.4.0 release checks.

**2026-12-27T13:05:01Z**

Fixed: the UI test APK registers no test until the driver opens pidroid-debug://ui-go (debug build only), so the start run.cloud makes on install runs nothing. Checked on a run.cloud emulator with 90 s between create and the script's first step: that start logged only 'waiting for ui-go' and no test line; the journeys then passed from unused data.
