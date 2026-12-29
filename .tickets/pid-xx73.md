---
id: pid-xx73
status: in_progress
deps: []
links: [pid-hyyl]
created: 2026-12-29T16:43:16Z
type: bug
priority: 3
tags: [release-2-6, tests, flaky, ui]
---
# Flaky: calendar_turn_on_in_settings fails once with an undisposed SemanticsHandle

During the 2.5.0 release's full suite (2026-12-29), the Flutter test calendar_turn_on_in_settings failed once with an undisposed SemanticsHandle, then passed when its shard was rerun. Cause not looked into. Find the handle that is not disposed and fix the test or the code under it; do not skip the test.

## Acceptance Criteria

The test passes 20 runs in a row, with the cause named in the fix.

