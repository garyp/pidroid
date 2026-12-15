---
id: pid-65ma
status: closed
deps: []
links: []
created: 2026-12-15T00:29:08Z
type: bug
priority: 3
tags: [tests, core, flaky]
---
# Flaky: datadir reopen_while_a_forked_child_holds_the_lock_fd under compile load

core/pidroid-core/src/datadir.rs:391 'Err(Locked)' once in the lib pass of scripts/test.sh while the machine was compiling; 5 of 5 passes alone. The test relies on a 100 ms sleep before dropping the DataDir while a forked child (300 ms pre_exec sleep) holds the lock fd, so a loaded host that delays the fork breaks the ordering. See docs/agent-memory/test-timing.md. Found 2026-12-15.


## Notes

**2026-12-15T02:39:35Z**

Fixed without timing: the child reports from pre_exec over a pipe and blocks on a second pipe, so the test knows the child holds the lock fd (a reopen is Locked), then releases it, waits for its exit and reopens.
