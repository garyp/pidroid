---
id: pid-jbtb
status: in_progress
deps: []
links: []
created: 2026-12-26T07:56:06Z
type: chore
priority: 1
parent: pid-2jly
tags: [tests, tooling, conversation-and-approvals]
---
# Emulator journey: share a change to PiDroid's own code through a mock GitHub

Owner (2026-12-26): a journey against a mock GitHub server would help validate the 'edit own code' workflows. J55-J57 cover editing, proposing and installing on the device; nothing runs the sharing half. New journey in ui/integration_test/app_test.dart: branch the source folder from its shipped commit, commit a change, push it to github.com/garyp/pidroid with a pull request, edit the pull request, amend and force push, checking the approval cards and the mock's refs. scripts/emulator-selftest.sh starts scripts/emulator/mock-github.mjs (seeded from the checkout) and tunnel.mjs. Builds on PR 229 (pid-kvo8). Merges only after 2.2.0 is released. Does not cover fetching the real repository on the device (pid-b99w).

## Acceptance Criteria

UI_ONLY=share_own_change scripts/emulator-selftest.sh ui passes; the journey is in shards.txt and docs/testing/user-journeys.md.

