---
id: pid-cp9o
status: open
deps: []
links: []
created: 2026-12-15T03:46:24Z
type: task
priority: 2
parent: pid-0bg8
tags: [ext-providers, review, tests]
---
# Extension providers: race and coverage gaps

Deferred from the extension-providers task reviews (2026-12-14): (1) a window between hot_load of a new extension version and reapply_providers where the old provider declaration is still in force; (2) the provider id clash check counts only the active-or-latest version of each installed extension, not every stored version; (3) no tests cover provider calls when the agent is stopped for an installed (non-built-in) extension.

