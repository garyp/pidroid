---
id: pid-b9l1
status: open
deps: [pid-u9h8]
links: []
created: 2026-12-30T02:14:14Z
type: task
priority: 3
parent: pid-8far
tags: [runtime-js, ui, owner-observations, phase-9]
---
# Remove the deprecated resolvePath alias from pidroid:files

pid-u9h8 gives extensions node:path and keeps resolvePath in 2.6.0 as a one-line alias, because an installed extension is the user's data and an update that stops it loading is a breaking change that is not needed (architect's review of the npm loader plan, 2026-12-30; docs/superpowers/plans/2026-12-30-npm-loader.md, Task 6). Remove it in a later release. Before it can go, the app tells the user which installed extensions still import it, so the assistant can be asked to change them.

## Acceptance Criteria

The app has named the installed extensions that import resolvePath in an earlier release; resolvePath is gone from pidroid:files, with a release note.

