---
id: pid-l81i
status: closed
deps: [pid-3q46]
links: [pid-nfmh, pid-a2ta]
created: 2026-12-21T15:20:00Z
type: task
priority: 1
tags: [phase-8, runtime-js]
---
# Move ext-run out of the built-ins into the runtime, split into modules

Owner decision 35 (AGENTS.md, "Extensions stand alone; the core stays lean"): ext-run (runtime-js/src/builtins/ext-run/index.ts, the pidroid.ext-run task kind that runs extension handlers and their dialogs) is core, not an extension. It imports runtime internals (approvals.ts, host.ts, the handler registry in pidroid/ui.ts, attachments' input kind), calls private host functions (broker_task_ended, ui_custom_show, ui_run_notice), and the core names it: harness-adapter.ts imports startRun/answerRun/runsWaitingOnCards, wake.ts and ui-feed.ts hard-code its task kind, Rust calls runExtension/answerRun/liveRuns. Move it into the runtime proper (e.g. runtime-js/src/runs/), out of BUILTINS (derived.ts) so it is no longer listed as a built-in extension; it still registers its task kind with Durable. Split the 487-line file into modules: run lifecycle (gate, lease, version check, notices), dialogs and their surfaces, conversation calls (sendUserMessage, the run row). Source: owner, 2026-12-21.

## Acceptance Criteria

ext-run lives outside runtime-js/src/builtins/ and is not in BUILTINS; the task kind and signal are unchanged; the code is split into lifecycle, dialogs and conversation modules; runtime-js tests and the Rust ui_runs tests pass.

