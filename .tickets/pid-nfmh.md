---
id: pid-nfmh
status: closed
deps: [pid-3q46]
links: [pid-l81i]
created: 2026-12-21T15:20:00Z
type: feature
priority: 1
tags: [phase-8, runtime-js, docs]
---
# Give extension runs ctx.memo

A run's handler reruns from the top on every dialog answer, so code before a dialog must be idempotent (runtime-js/agent-docs/docs/extension-ui.md). Pi Durable's TaskRuntime has memo(name) / memo(name, candidate) (durable, first write wins; README "Tools that park" uses it for idempotency keys). Expose it to handlers as ctx.memo on RunContext (runtime-js/src/pidroid/ui.ts), backed by the run task's runtime.memo with the names namespaced so they cannot collide with the runner's own. Document the idempotency-key pattern in extension-ui.md. Source: owner, 2026-12-21.

## Acceptance Criteria

ctx.memo(name, value) returns the first stored value across reruns and ctx.memo(name) reads it; values must be JSON; a runtime-js test covers a rerun after a dialog answer; extension-ui.md documents it.

