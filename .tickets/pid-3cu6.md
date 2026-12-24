---
id: pid-3cu6
status: closed
deps: []
links: []
created: 2026-12-24T20:45:09Z
type: bug
priority: 2
tags: [release-ci, tooling]
---
# Fix emulator-release.sh: known-limits copy and Node warnings in CLI JSON

The update rehearsal failed on the 2.1.0 release commit for two script reasons: its release-check copy did not include docs/release/known-limits.md, and Node's experimental proxy warning on stderr broke the parse of the runcloud CLI's JSON in a cloud session.

