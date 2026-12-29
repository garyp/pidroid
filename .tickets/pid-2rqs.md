---
id: pid-2rqs
status: open
deps: [pid-0q79]
links: []
created: 2026-12-28T12:56:21Z
type: task
priority: 2
parent: pid-8far
tags: [release-2-6, core, runtime-js, security, owner-observations]
---
# Move git to a standalone extension

git needs isomorphic-git, which PiDroid patches to cap object sizes; a standalone extension gets the unpatched package. Recommended: cap the size in PiDroid's inflate or upstream, not per-extension patches. Design: docs/superpowers/specs/2026-12-28-packages-on-the-phone-design.md, sections 4.4 and 5.3.

## Acceptance Criteria

git ships as a standalone extension with the size cap kept.


## Notes

**2026-12-28T16:04:22Z**

Design review of pid-5sk5, 2026-12-28: that work takes the isomorphic-git patches from three places to about ten (runtime-js/build-config.json), and patches are for PiDroid's own build only. So a standalone git extension needs to carry its own patched copy of isomorphic-git, unless upstream takes the hooks.
