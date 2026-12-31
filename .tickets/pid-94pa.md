---
id: pid-94pa
status: open
deps: []
links: []
created: 2026-12-31T17:14:02Z
type: chore
priority: 3
tags: [tests, ui, review]
---
# Tighten the journey cleanup between tests

Review of pid-4r18, all in ui/integration_test/app_test.dart: clearPending misses a running turn in a conversation that is not shown and has no card yet (track the conversations a test used, or soften the comments); one Inbox pass only, so an ask with no conversationId can come back; _ms is recorded before cleanup, so the 2 s per test is missing from durations.txt and shard balance; the search word 'later' (the test server's name) is ordinary English.

## Acceptance Criteria

Each is fixed or the ticket says why not

