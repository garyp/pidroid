---
id: pid-t2aw
status: open
deps: []
links: []
created: 2026-12-15T03:46:24Z
type: chore
priority: 3
parent: pid-0bg8
tags: [ext-providers, review]
---
# Extension providers: small code tidy-ups from review

Deferred minors from the extension-providers task reviews (2026-12-14): (1) reapply_providers' error path does not set providers_dirty, so a failed re-apply is not retried on the next sync; (2) the sync_providers doc comment carries a process label ("Task 8 review"), which CLAUDE.md's comment rules forbid; (3) a doc line in runtime-js/src/providers.ts (apply) and lines in core/pidroid-core/src/providers/registry.rs are wider than the line limit; (4) audit the extension fixtures' `export default` shapes against the loader's provider export checks.

