---
id: pid-gs86
status: open
deps: []
links: []
created: 2026-12-31T07:54:49Z
type: bug
priority: 3
tags: [core, ux, release-2-7]
---
# Don't show the raw network error when a package download fails at install

The install card's download failure reads 'the npm registry could not be reached (<raw error>)' (core/pidroid-core/src/ext/install.rs, formats Reason directly). The look-up message says '(no connection)' instead. Product manager (2026-12-31): P3 if not in 2.6.0.

