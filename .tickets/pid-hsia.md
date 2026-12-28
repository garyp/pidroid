---
id: pid-hsia
status: in_progress
deps: []
links: []
created: 2026-12-28T11:55:41Z
type: chore
priority: 1
tags: [release, owner-observations]
---
# Publish releases without the owner; the owner reviews the notes before the build

Owner (2026-12-28): ask them to test only when a release has something specific that needs an on-device test, otherwise publish without a smoke test; they review the release notes once ready and before the release is finished. Change docs/release/checklist.md and AGENTS.md, and add a way to publish the draft from a workflow, since a cloud session cannot write releases.

