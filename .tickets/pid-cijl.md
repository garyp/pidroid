---
id: pid-cijl
status: open
deps: []
links: []
created: 2026-12-28T07:56:32Z
type: chore
priority: 4
tags: [android, owner, tests]
---
# Run the runtime split measurement on a Pixel once (README item 38)

ui/android/README.md item 38 (selftest/splitprobe, about 12 minutes, with a forced doze) needs a real phone and has not been run on any release. Product manager, 2026-12-28: taken off the per-release Pixel list (docs/release/checklist.md) to keep the owner's phone checks few; run it once when the owner has time, or when the runtime split or its process importance changes. Split from pid-dzh4.

## Acceptance Criteria

The measurement is recorded once on a Pixel, or the owner drops it.

