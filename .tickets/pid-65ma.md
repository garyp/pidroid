---
id: pid-65ma
status: open
deps: []
links: []
created: 2026-12-15T00:29:08Z
type: bug
priority: 3
tags: [tests, core, flaky]
---
# Flaky: datadir reopen_while_a_forked_child_holds_the_lock_fd under compile load

core/pidroid-core/src/datadir.rs:391 'Err(Locked)' once in the lib pass of scripts/test.sh while the machine was compiling; 5 of 5 passes alone. The test relies on a 100 ms sleep before dropping the DataDir while a forked child (300 ms pre_exec sleep) holds the lock fd, so a loaded host that delays the fork breaks the ordering. See docs/agent-memory/test-timing.md. Found 2026-12-15.

