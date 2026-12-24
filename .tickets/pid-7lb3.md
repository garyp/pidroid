---
id: pid-7lb3
status: open
deps: []
links: []
created: 2026-12-24T22:05:28Z
type: feature
priority: 3
parent: pid-40lr
tags: [core, ux, security]
---
# Ask once for the files a checkout or merge removes

The git tool's folder approval (pid-kdt0) covers creating and changing, never removing, so a checkout, merge or pull that removes files asks for each file it removes, and a clone that fails part-way asks before removing the partial clone. Decide whether such an operation may ask once to delete in the folder, or remove what it made itself without asking.

