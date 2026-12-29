---
id: pid-u2z3
status: in_progress
deps: [pid-98fe, pid-brni, pid-qabj]
links: []
created: 2026-12-28T12:56:21Z
type: task
priority: 2
parent: pid-8far
tags: [core, security, release-2-6]
---
# Package store: shipped layer, checked download and capped unpack

The core store of whole packages by integrity hash, in a read-only shipped layer and a downloaded layer; fetch from registry.npmjs.org as a user job over the lock's exact addresses; sha512 over the compressed file; unpack in the converter and check what comes back; a mock registry for tests. Design: docs/superpowers/specs/2026-12-28-packages-on-the-phone-design.md, sections 3, 4.1, 5.2 and 5.3.

## Acceptance Criteria

Hostile and wrong packages are refused in tests, and nothing is half stored.


## Notes

**2026-12-28T14:23:07Z**

From the spike (pid-98fe): packages need their own unpacker, canonical tarball addresses and name checks (design section 5.2). Architect, 2026-12-28: of pid-btix only its build step 1 (the shared review and the extension kind) is needed.

**2026-12-29T00:17:05Z**

Applying a review holds the agent slot for its whole duration, so a long apply blocks shutdown. Extension installs are short; a package install kind must not hold the slot that long (found in code review of pid-qabj).

**2026-12-29T13:49:26Z**

2026-12-29, owner decision 40: no fixed cap on download or unpack. Stream to storage; the limit is free storage with a reserve, and the lock's hash stops a wrong download. See the note of this date on pid-8far and wait for the architect's changed design text.
