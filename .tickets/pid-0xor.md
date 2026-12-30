---
id: pid-0xor
status: in_progress
deps: []
links: []
created: 2026-12-30T03:21:52Z
type: bug
priority: 1
tags: [runtime-js, git]
---
# Two git calls at once can fail with "incorrect header check"

In v2.5.0 every read of a git pack shares one object for the entry header read last (runtime-js/src/builtins/git/entries.ts, `header`). `headerAt` fills it and its caller reads it after an await, so another git call in any repository can overwrite it in between: the first then reads its object by the other's header and fails with "inflate: incorrect header check" or "The repository's data is damaged". Any command that reads packed objects can hit it (objects.ts, receive.ts), when two run at the same time, from one script, or from two conversations.

## Acceptance Criteria

Readers of packs that run interleaved each use their own header, with a test that fails without the fix.

