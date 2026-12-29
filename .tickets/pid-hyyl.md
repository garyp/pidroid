---
id: pid-hyyl
status: open
deps: []
links: [pid-xx73, pid-018t]
created: 2026-12-29T16:43:16Z
type: chore
priority: 1
tags: [release-2-6, tooling, tests, docs, owner-observations]
---
# Run the release's full suite once, and its parts side by side

Input for the 2.5.0 retrospective. Owner, 2026-12-29: "Why is the 2.5.0 release taking so long?" The cause (coordinator's account): the release checklist (docs/release/checklist.md) repeats the full suite on the final commit after it already passed on an earlier one. For 2.5.0 the repeat ran from 13:29 to 16:39 UTC, though only docs, tickets, two test files and versionName had changed. In the repeat the core sections took about 1.5 hours, and the app build, emulator journeys and upgrade test took most of the rest.

To consider: run the full suite once, on the final commit; or, after a late change, repeat only what that change could affect (scripts/pr-checks.sh already picks checks by changed files); and run the core tests and the emulator tests side by side, not one after the other. Keep the rule that the published build is the one that was tested. The owner's standing guidance applies: lean testing, expensive tests run locally, CI only for the standard PR checks.

Two tests also cost time in this release: ext_propose::shipped_example_installs_and_shares (pid-018t) and calendar_turn_on_in_settings (linked ticket).

## Acceptance Criteria

The checklist and scripts/test.sh are changed so a release with only late docs, tickets or version changes does not rerun the whole suite, core and emulator parts can run at the same time, and the next release records how long its checks took.


## Notes

**2026-12-29T16:43:38Z**

Owner, 2026-12-29: "In addition to your suggestions, it sounds like test reruns are costing a lot of time. Is it possible to reduce the number of reruns or only rerun failed tests?" What the coordinator saw in the 2.5.0 run: the core test's five reruns were already limited to that one test and took under a minute. The emulator journeys were the costly case: shard 3 is fail-fast, so it stopped at calendar_turn_on_in_settings, and all 21 of its journeys were rerun, about 17 minutes including the build and emulator start. To consider: let a shard carry on after a failure, then rerun only the failed journeys (UI_ONLY in scripts/emulator-selftest.sh already selects journeys); reuse the built APK for a rerun; and fix flaky tests at their cause (pid-xx73, pid-018t). A failure that passes on a rerun is still reported and ticketed. Added to the acceptance: after a journey fails, only the failed journeys are rerun, with the same APK.
