---
id: pid-uspw
status: open
deps: []
links: []
created: 2026-12-23T16:14:16Z
type: chore
priority: 4
tags: [core, security]
---
# Harden the extension snapshot walk with walkdir 3's cursor API

walkdir 3 (in the tree since #164) has a cursor API that could tighten core/pidroid-core/src/ext/snapshot.rs against the tree changing during the walk. Check whether it closes a real gap first.

