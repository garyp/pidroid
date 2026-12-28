---
id: pid-10x0
status: in_progress
deps: [pid-w3eh]
links: []
created: 2026-12-27T19:45:38Z
type: task
priority: 2
parent: pid-brni
tags: [runtime-js, core, release-2-5]
---
# Move the core modules out of runtime-js/src/builtins

Fifteen of the 28 built-ins are core, not extensions (owner decision 35): move them into the runtime proper in one PR with no behaviour change. Source: Architect's survey: docs/superpowers/specs/2026-12-27-builtins-extensions-and-core-survey.md, section 1. Order (architect): the pid-jlvo design, then its build (pid-w3eh), then this.

## Acceptance Criteria

builtins/ holds only standalone extensions and those waiting on the API tickets; tests pass unchanged.

