---
id: pid-urck
status: open
deps: []
links: [pid-018t]
created: 2026-12-29T20:06:08Z
type: bug
priority: 3
tags: [tests, flaky, core]
---
# A candidate build times out when the machine is heavily oversubscribed

jsbuild::candidate::pipeline_tests failed with 'Preparing PiDroid did not run: timed out. Try again.' (about 30 s each, many at once) when 16 tests ran beside an Android NDK and Gradle build on 4 cores (load average 16-26), and on 2026-12-29 in a stress run beside such a build. The deadline is convert-wire's BUNDLE_DEADLINE (30 s), the product's own, and the tests bundle with the debug build of Rolldown. Without the competing build they passed (see pid-018t's closing note). Decide whether the tests need fewer of them side by side (nextest threads-required) or the deadline needs its measurement revisited; see AGENTS.md on limits.

## Acceptance Criteria

The pipeline tests pass beside another heavy build, or running them beside one is ruled out in writing.

