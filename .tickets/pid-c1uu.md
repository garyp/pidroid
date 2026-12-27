---
id: pid-c1uu
status: closed
deps: []
links: []
created: 2026-12-27T14:22:33Z
type: bug
priority: 2
parent: pid-tg2e
tags: [ui, release-2-4]
---
# A script shows 'Waiting for you' while its nested call is only running

A tool slot Durable reports as 'waiting' is parked on its own nested calls, not on the user, but the chat row (ui/lib/conversation/tool_row.dart, _status) shows it as 'Waiting for you'. Seen on a run.cloud emulator (2026-12-27, pid-dtdj screenshots): after allowing a script's web_fetch, the nested row said Running while the script line still said Waiting for you for several seconds.

## Acceptance Criteria

A script whose nested call is running and needs nothing from the user does not say 'Waiting for you'.


## Notes

**2026-12-27T14:54:08Z**

Fixed on claude/project-thread-uq964f with pid-dtdj: a reported 'waiting' reads 'Waiting'; 'Waiting for you' only with a pending approval (ui/test/codemode_view_test.dart, conversation_test.dart).
