---
id: pid-dkf3
status: in_progress
deps: []
links: []
created: 2026-12-28T11:31:33Z
type: bug
priority: 1
tags: [core, runtime-js]
---
# A scheduled run fails with no_model when its provider's model list has not been fetched yet

Owner report, 2026-12-28: the scheduled daily news brief keeps failing with 'no_model: Model ext-tinfoil/<id> is not available', and Retry works; at times the model picker lists no Tinfoil models until a refresh.

Cause (reproduced on v2.3.0 and main 7385d770): an extension provider with a dynamic model list starts empty (runtime-js/src/builtins/tinfoil/provider.ts), nothing is stored (createModels gets no modelsStore), and the boot fetch in runtime-js/src/providers.ts #refreshModels is not awaited, retried or recovered after a failure. Only Send and Retry wait for it (checkModel in harness-adapter.ts), and boot waits only for the default model's provider. A scheduled prompt (core/pidroid-core/src/schedule/task.ts) goes straight to Pi Durable, which looks the model up synchronously. Runs resumed after the process died have the same race.

## Acceptance Criteria

A scheduled or resumed run waits, bounded, for its provider's model list; a failed fetch is tried again; the last good list is stored and used while offline; regression tests cover a slow list, a failed then recovered fetch, offline with a stored list, and a resumed run.

