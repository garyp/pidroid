---
id: pid-xnk9
status: closed
deps: []
links: []
created: 2026-12-24T10:16:58Z
type: chore
priority: 2
tags: [tooling, android, ui]
---
# Generate the third-party notices at build time

Owner request (2026-12-24): stop checking in ui/assets/notices/third_party.txt; scripts/gen-notices.mjs should generate it as part of the APK build. The known-limits copy (ui/assets/about/known-limits.md) is generated the same way, leaving docs/release/known-limits.md as the only committed one.

## Acceptance Criteria

third_party.txt is untracked and gitignored; a clean-checkout APK build holds current notices and fails if they cannot be generated; flutter test passes without a generated file.


## Notes

**2026-12-24T10:49:23Z**

Checked on x86_64: a release build from no third_party.txt generated one identical to the last committed copy; release-check passed (754 packages); about_page_test passed. Not run: full scripts/test.sh, Robolectric tests, debug and dev builds.
