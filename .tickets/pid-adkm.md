---
id: pid-adkm
status: in_progress
deps: [pid-40lr]
links: []
created: 2026-12-26T08:20:38Z
type: bug
priority: 2
parent: pid-2jly
tags: [core, security, conversation-and-approvals]
---
# Leave only the clashing extension off when a new built-in takes an installed extension's name

From the architect's view on pid-gbuu (2026-12-26, read from the code, not run): when a newer PiDroid adds a built-in extension whose name an installed extension already has (for example the user's own 'github'), that name becomes reserved. ExtensionStore::query then fails for the whole list, because to_version (core/pidroid-core/src/ext/store.rs) returns an error for that row and query collects them all, so load_extensions (core/pidroid-core/src/agent.rs) loads none of the user's extensions.

Reproduce it first with a test. Then make a clash affect that one extension only: it is left off, its data is kept, and the user gets one notice that names it and says why. The other installed extensions load as before. 2.2.0 is not affected: it has the same built-in folders as 2.1.0. This blocks adding any built-in, so it blocks pid-gbuu. A tool of the same name in another extension is a separate case that is already handled.

## Acceptance Criteria

With an installed extension named like a newly added built-in, the other installed extensions still load, the clashing one is off with its data kept, and one notice names it; a test covers it.

