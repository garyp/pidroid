---
id: pid-smi2
status: closed
deps: []
links: [pid-e49d]
created: 2026-12-31T10:11:48Z
type: bug
priority: 1
tags: [tests, release-2-6]
---
# Fix journey mcp_server_add_and_call: its 'mocktest note' search loads the git tool

In the 2.6.0 device checks on bf390d55 (2026-12-31) the ui journey mcp_server_add_and_call (ui/integration_test/app_test.dart) timed out waiting for an answer holding '- git:', in the sharded run and again alone with the same APK.

Cause: #498 (pid-fe05) added the word note to the git tool's description (runtime-js/src/builtins/git/index.ts). The journey's first tool_search, 'mocktest note', now loads git along with the two mock tools and ticket_write, so the later 'isomorphic-git' search has only github left to load. The app behaves as designed.

Fix: change the first query to one that matches no built-in, e.g. 'mocktest notebook'. A diagnostic run of bf390d55 with only that change passed the whole journey (1 passed, 0 failed).

## Acceptance Criteria

mcp_server_add_and_call passes on an emulator.

