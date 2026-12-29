---
id: pid-hyyl
status: closed
deps: []
links: [pid-xx73, pid-018t, pid-w425, pid-3zgj]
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

**2026-12-29T17:10:59Z**

Measured 2026-12-29 from the 2.5.0 final-commit core run log (/tmp/rel250b/test.log in that session's container; not committed). No test or config change.

**Compile vs run.** Run time dominates. Cargo's own "Finished ... in" lines add up to about 13 min over all core sections; the workspace section's test build was 1m 56s (plus 7 s for the two children) against a 3,556 s run. nextest summaries add up to about 63 min: workspace 3,556 s (3,137 tests passed, 9 skipped, 26 binaries), remote 187 s (153 tests, 1 failed), lib without hooks 25 s (634), bundle with Rolldown 24 s (29), one no-hooks test 1 s. npm test reports 263 s. The file's creation and last write are 13:30:44 and 14:52:41 UTC (82 min), so about 1 min is neither a cargo build line, a nextest run nor npm test (npm ci and build, audits, format, doctests); the log has no timestamps to split it, and it stops at the remote section's failure (no cleanup section).

**Concurrency.** Tests ran many at once. The log states neither the core count nor test-threads. The container it ran in has 4 cores (nproc, checked afterwards), no .cargo setting or NEXTEST variable seen there overrides test-threads, so nextest's default of one slot per core applies. Inferred from the log: per-test times sum to 12,277 s over 3,556 s of wall clock, 3.45 tests running on average; counting tests that reserve every slot as 4, slots were about 95% busy. The log does not record start times, so the number running at any moment cannot be read from it.

**nextest settings** (core/.config/nextest.toml). Two make tests run without company:
- threads-required = "num-cpus": the test runs alone. 21 such tests ran in the workspace pass, 401 s in all (11% of its wall clock), 293 s of it three git_tool clone tests (a_few_files_in_a_huge_repository 123 s, clones_100_000_files 96 s, stop_ends_a_clone_in_each_phase 75 s).
- test group "timing", max-threads = 1: its members run one at a time among themselves, beside other tests. 29 ran, 195 s in all (45 s from members that do not also reserve every slot).

**Slowest tests** (seconds; % of 3,556 s is how long each was running, not what removing it would save):
source_install::a_failed_start_on_low_storage_is_not_counted 173 (4.9%), provider_spike::spike_each_row 125 (3.5%), git_tool::a_few_files_in_a_huge_repository 123 (3.4%, alone), git_tool::whole_tree_commands_on_the_widest_folder_they_take 122 (3.4%), pidroid-cli export_then_restore 104 (2.9%), providers_runtime::first_key_of_any_row_boots 104 (2.9%), git_tool::clones_100_000_files 96 (2.7%, alone), source_install::a_failed_restart_on_low_storage_does_not_park_the_version 77, git_tool::stop_ends_a_clone_in_each_phase 75 (alone), source_install::looping_module_overlay_ends_on_the_base_with_an_inbox_item 72. 16 tests took over 60 s (1,451 test-seconds); 428 took over 10 s (8,629 of the 12,277).

**Test groups**, share of the run's 4 x 3,556 slot-seconds (a test that runs alone counts 4 times), about the wall-clock share: git_tool 11.5% (~409 s), source_install 5.9% (~209 s), ext_loader 4.4% (~156 s), jsbuild lib tests 3.5%, ui_runs 3.5%, export 2.7%, signin_mcp_app 2.5%, conversation_grants 2.5%. By binary, pidroid-core's integration binary (2,280 tests) is 86% and pidroid-core's unit tests (653) 7%. With 3.45 tests running on average, no single test sets the length of the run: the total test time over the cores does.

**Sessions.** The checklist asks for two cloud sessions at once, but this round ran sequentially in one (coordinator's account). No second session was requested; there was no technical decision behind it beyond the agent working in one container with limited disk (the testers deleted build outputs to fit). The log does not show this.

**2026-12-29T17:27:28Z**

2.5.0 retrospective, what would save most (estimates from the timing note above and the released-commit log times: core 13:30-14:53, UI/Android 15:00-15:22, self-tests 15:30-15:39, journeys 15:39-16:03 and a shard rerun 16:07-16:24, upgrade 16:24-16:39 UTC; 3h09 in all).
1. Do not repeat the round (above).
2. Two sessions, no code change: suite in one (about 1h50), self-tests, journeys and upgrade in the other (about 1h05 plus its own build). A round then takes about 1h50 and a bit. The checklist already says so, but a thread cannot open a second session itself: the step should say to ask the coordinator for a second thread.
3. Then split the core suite over two sessions with scripts/test.sh --partition K/N: its 83 min becomes roughly 45 to 50 (each part pays the 13 min of builds again), so with three sessions the longest leg is the journeys and upgrade leg, about 1h10. It costs one more cold build and its credits.
Speeding single tests saves less: see pid-3zgj for per-test start-up.
Also: between the tested commit 8aef375e and the released 33b7328b two agent-docs files under runtime-js/ changed, which ship in the app, besides docs, tickets, two test files and versionName. A rule that skips reruns must count them.

**2026-12-29T17:51:59Z**

Done: scripts/release-retest.sh (a later commit reruns only what it can affect), the ui journeys carry on past a failure and print a rerun of the unpassed ones with the same APK, and the checklist: a second thread from the coordinator, a split core suite as an option, check times recorded. scripts/test.sh needed no change for this: its --only and --partition already cover it. The 2.6.0 release records its times.
