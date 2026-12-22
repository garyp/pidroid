---
id: pid-f95l
status: open
deps: []
links: []
created: 2026-12-22T14:53:17Z
type: chore
priority: 2
tags: [runtime-js, core, upstream]
---
# Upgrade rquickjs to 0.15 once quickjs-ng lets scripts catch out-of-memory

rquickjs 0.15.0 (quickjs-ng 0.18.0) makes a memory-limit OOM skip JS try/catch: 'try { new ArrayBuffer(1<<30) } catch (e) { 2 }' throws 'out of memory' out of eval (2026-12-22; 0.14.0 catches it). codemode's heap_bomb_is_out_of_memory fails on it. Check newer releases, and report upstream if unfixed. The 0.15 port also needs: execute_pending_job is gone (Engine::flush and Vm::drain step one job with qjs::JS_ExecutePendingJob); async_with, idle and drive return Result<_, JobError>, so a job that throws now cancels the command, and drive must be re-polled after an error.

