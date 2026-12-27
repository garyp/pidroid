---
id: pid-jm8t
status: in_progress
deps: []
links: []
created: 2026-12-27T11:40:36Z
type: bug
priority: 1
tags: [runtime-js, core, owner]
---
# Find why opening a conversation hit 'runtime heap exhausted' after the 2.3.0 update

Seen 2026-12-27 on the published 2.3.0, right after updating from 2.2.0: opening an existing conversation failed with a runtime heap error toast; a second try worked. Investigation so far: the failing conversation's stored data, rebuilt locally on main, starts and opens at about 19 MiB of the 256 MiB heap cap (still opens with a 24 MiB cap), so that conversation alone is not the cause. Not reproduced. A bug report leaves out other conversations and telemetry, so it cannot show what else held the heap; the limit error reaches whichever command first observes it (core/runtime/src/runtime/actor.rs Poison), which need not be the one that used the memory. Data: a limit trip replaces the runtime and rolls back any open transaction. Follow-up to consider: keep the heap size and what was running when a runtime restarts, and put it in the bug report.

## Acceptance Criteria

The cause is found and fixed with a test that uses made-up data, or the owner decides to close it.

