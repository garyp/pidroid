---
id: pid-j4o5
status: open
deps: []
links: []
created: 2026-12-27T02:14:10Z
type: bug
priority: 3
tags: [tests, flaky, conversation-and-approvals]
---
# approval_always_and_revoke failed twice on the emulator, cause unknown

Seen on c58cf475 (2.3.0 release checks, 2026-12-27), journey approval_always_and_revoke in ui/integration_test/app_test.dart. First failure: no approval card within 20 s; the core was slow to start (home_ms=24636). Second: at the third write the drawer badge showed 2, not 1, and two write cards were pending from that conversation. Cause unknown; it could be a write asking twice, or a write not covered by 'Always'. 4 passes and 3 logged runs did not reproduce it. Logs are in the project folder, release-2.3.0/logs (shard-2.out, ui.log, ui-s2r.log).

## Acceptance Criteria

The cause of both failures is known and the app or the journey is fixed.

