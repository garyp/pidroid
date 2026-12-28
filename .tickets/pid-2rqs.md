---
id: pid-2rqs
status: open
deps: [pid-0q79]
links: []
created: 2026-12-28T12:56:21Z
type: task
priority: 2
parent: pid-8far
tags: [release-2-6, core, runtime-js, security]
---
# Move git to a standalone extension

git needs isomorphic-git, which PiDroid patches to cap object sizes; a standalone extension gets the unpatched package. Recommended: cap the size in PiDroid's inflate or upstream, not per-extension patches. Design: docs/superpowers/specs/2026-12-28-packages-on-the-phone-design.md, sections 4.4 and 5.3.

## Acceptance Criteria

git ships as a standalone extension with the size cap kept.

