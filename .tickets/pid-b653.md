---
id: pid-b653
status: open
deps: []
links: []
created: 2026-12-28T11:45:54Z
type: bug
priority: 4
tags: [ui, core, review]
---
# Edge cases when opening a search result at its match

Review leftovers of pid-jly5: sending or switching tabs while showEntry pages back still applies the jump (ui/lib/shell.dart _openAt); a drag during an in-flight reveal is overridden (ui/lib/conversation/feed_scroll.dart); App::cancel_request applies a cloned feed push that a newer one can overtake (core/pidroid-core/src/ui/app.rs), as show_entry no longer does.

