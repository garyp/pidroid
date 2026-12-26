---
id: pid-hq8w
status: open
deps: []
links: []
created: 2026-12-26T08:50:54Z
type: bug
priority: 3
tags: [review, core]
---
# An update check that closes PiDroid every time is retried at each start

If the check of the user's code edits after an app update takes the process down every time, it does not finish, so it is not counted as one of the three deferred tries (core/pidroid-core/src/jsbuild/reconcile.rs, DEFERRED_TRIES) and runs again at each start: a possible crash loop. Found by reading the code, not reproduced. Cut from docs/release/known-limits.md (owner, 2026-12-26: only major or surprising limits are listed). Related: pid-gykd.

