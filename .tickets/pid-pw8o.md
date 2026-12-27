---
id: pid-pw8o
status: closed
deps: []
links: []
created: 2026-12-27T06:29:19Z
type: bug
priority: 4
tags: [ui, release-2-5]
---
# Run row label can keep a stale /name:n suffix after an extension is turned off

Turning an extension off publishes the watch_extensions event before the runtime reports its new command list, so the conversation page may read the old labels. They are read again at the next new run row.


## Notes

**2026-12-27T22:53:10Z**

Root cause: the page read commands() only on watch_extensions, which the extension store's change publishes before the runtime reports ui_commands. ExtCommands now calls back on a change of the list and the app sends watch_extensions again.
