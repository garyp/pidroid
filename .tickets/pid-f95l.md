---
id: pid-f95l
status: closed
deps: []
links: []
created: 2026-12-22T14:53:17Z
type: chore
priority: 2
tags: [runtime-js, core, upstream]
---
# Upgrade rquickjs to 0.15 (RUSTSEC-2026-0709)

rquickjs 0.15.0 (quickjs-ng 0.18.0) makes a memory-limit OOM skip JS try/catch: 'try { new ArrayBuffer(1<<30) } catch (e) { 2 }' throws 'out of memory' out of eval (2026-12-22; 0.14.0 catches it). codemode's heap_bomb_is_out_of_memory fails on it. The change is deliberate upstream (quickjs-ng #1810, #1814); PiDroid stays on stock 0.15. The 0.15 port also needs: execute_pending_job is gone (Engine::flush and Vm::drain step one job with qjs::JS_ExecutePendingJob); async_with, idle and drive return Result<_, JobError>, so a job that throws now cancels the command, and drive must be re-polled after an error.


## Notes

**2026-12-22T21:00:34Z**

Upgraded to rquickjs 0.15.0 (quickjs-ng 0.18.0), fixing RUSTSEC-2026-0709. Accepted behaviour change: a refused allocation and other engine InternalErrors usually skip JS catch/finally (executor and async-generator OOMs still reject; a tiny-object OOM can still be caught as null). A job that dies that way discards the engine (HeapExhausted for out of memory); a job that throws a catchable error is logged and cancels no command. quickjs-ng 0.18 also finds a single character with memchr, so slow-native test fixtures use a two-character needle.

**2026-12-27T15:58:16Z**

2026-12-27: part of 'EIO: out of memory' may be uncollected garbage rather than live memory; see pid-jm8t's fix. Retry the clone after it.
