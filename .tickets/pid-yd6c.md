---
id: pid-yd6c
status: open
deps: []
links: []
created: 2026-12-28T11:57:02Z
type: task
priority: 2
tags: [docs, tooling]
---
# Start the release test round only after the last scoped change merges

2.4.0 retrospective. The 2.4.0 full round (suite, self-tests, journeys, update check) started at 16:44 UTC while pid-141c was still being built, to save time. When it merged (19:01) the whole round ran again and the signed draft was not ready until 21:57. Add to docs/release/checklist.md section 1: start the full round once every change in the release's scope has merged. Work that can safely run earlier (version PR draft, seeding the last release's state on an emulator) still does. Edits the same file as the release-process change the 2.4.0 release thread is making.

## Acceptance Criteria

The checklist says when the full round may start.

