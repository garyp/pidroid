---
id: pid-puys
status: in_progress
deps: []
links: []
created: 2026-12-24T21:56:34Z
type: task
priority: 1
tags: [tooling, docs]
---
# Shorten the release process

Owner chose all four changes on 2026-12-24 (analysis: https://claude.ai/artifact/VdqxmBxeiVqvqbkWNYkLTE). (1) docs/release/checklist.md: run the full suite and the journeys/self-tests in parallel, in two cloud sessions, not in full.yml. (2) Don't rerun them when only versionName and docs/CHANGELOG.md changed since they passed. (3) .github/workflows/release.yml publishes a draft Release, which the owner or agent publishes once the tests pass. (4) Replace the same-code rehearsal in scripts/emulator-release.sh with an upgrade test from the last release's x86_64 builds, re-signed with a throwaway key, so no extra builds are needed. PR #192 also edits scripts/emulator-release.sh.

## Acceptance Criteria

The checklist, release.yml and the upgrade test match the four changes, and the upgrade test passes from v2.1.0 on run.cloud.

