---
id: pid-xx73
status: closed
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


## Notes

**2026-12-29T20:06:17Z**

Cause: each screen read of the run's driver turns Android accessibility on for about 50 ms, and Flutter's binding holds a SemanticsHandle meanwhile. This journey ends about a second after its drive's tap, while the driver is still reading to see the dialog gone, so now and then the end-of-test check found the extra handle. pidroidTest releases the platform's handle as a test ends (ui/integration_test/platform_semantics.dart).

**2026-12-29T20:54:27Z**

Verified on run.cloud: calendar_turn_on_in_settings passed 20 runs in a row with the fix, on one APK. Earlier in the same series one run failed before any test ran ('pidroid-debug://ui-go did not open').
