---
id: pid-98fe
status: closed
deps: []
links: []
created: 2026-12-28T12:55:49Z
type: task
priority: 1
parent: pid-8far
tags: [release-2-6, design, core]
---
# Spike: npm packages on an emulator (Rolldown, deno_npm, hostile tarballs, npm lock)

Prove on an emulator what docs/superpowers/specs/2026-12-28-packages-on-the-phone-design.md assumes, before anything is built:

1. An extension with a dependency (yaml) bundled from a lock runs in QuickJS, on the desktop and on an emulator.
2. Shared packages are kept out of the bundle by a Rolldown plugin, for ES and CommonJS packages; other subpaths of a shared package are refused (section 4.2).
3. deno_npm resolves in the converter from an in-memory registry: unmet-peer diagnostics, overrides for shared packages, our own comparison of dependencies ranges for the warning (section 4.2).
4. Hostile tarballs and registry documents are refused: path escapes, links, duplicates, size bombs, wrong hash, wrong address (section 5.2).
5. Whether npm accepts a lock written from a deno_npm resolution (section 6).

Spike code stays off main. Result goes in a report under docs/superpowers/spikes/.

## Acceptance Criteria

Each of the five points is answered yes or no with what was run; the report says what changes in the design.


## Notes

**2026-12-28T14:23:07Z**

All five points yes, 4 and 5 with conditions. Report: docs/superpowers/spikes/2026-12-28-npm-packages.md; the design takes its findings. Spike code is kept off main as a patch in the project files (spikes/pid-98fe-spike-code.patch).
