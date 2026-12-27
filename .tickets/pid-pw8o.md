---
id: pid-pw8o
status: open
deps: []
links: []
created: 2026-12-27T06:29:19Z
type: bug
priority: 4
tags: [ui, release-2-5]
---
# Run row label can keep a stale /name:n suffix after an extension is turned off

Turning an extension off publishes the watch_extensions event before the runtime reports its new command list, so the conversation page may read the old labels. They are read again at the next new run row.

