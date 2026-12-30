---
id: pid-neg4
status: closed
deps: []
links: [pid-ruzu]
created: 2026-12-28T20:55:52Z
type: feature
priority: 3
tags: [core, runtime-js, limits, release-2-6]
---
# Push more than 32 MB from the git tool: stream request bodies

One push sends at most 32 MB, because fetch takes a whole request body of at most 32 MiB (runtime-js/src/builtins/git/pack-write.ts; docs/superpowers/plans/2026-12-28-git-packs-in-the-extension.md, section 4). A streamed request body in fetch would remove the limit. The priority is a placeholder for the product manager.

## Acceptance Criteria

A push of a 100 MB file succeeds without holding it in memory.


## Notes

**2026-12-29T13:53:43Z**

Limits audit: the request body needs streaming and the 60 s header timeout needs to be idle-based, together. Now under epic-tag limits; see docs/superpowers/references/2026-12-29-limits-audit.md.

**2026-12-29T21:32:27Z**

Built on branch claude/project-thread-ho193m, not merged. Measured in a debug build: 100 MB pushed with the runtime's peak at 49 MiB; 90 MB over 2 Mbit/s in 366 s, peak 52 MiB; 64 files of 900 kB from an Android emulator to the mock GitHub in 34 s. Not checked against github.com: no token that can push was at hand.

**2026-12-30T09:36:00Z**

Done in PR #448.
