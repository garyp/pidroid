---
id: pid-neg4
status: open
deps: []
links: [pid-ruzu]
created: 2026-12-28T20:55:52Z
type: feature
priority: 3
tags: [core, runtime-js, release-2-6]
---
# Push more than 32 MB from the git tool: stream request bodies

One push sends at most 32 MB, because fetch takes a whole request body of at most 32 MiB (runtime-js/src/builtins/git/pack-write.ts; docs/superpowers/plans/2026-12-28-git-packs-in-the-extension.md, section 4). A streamed request body in fetch would remove the limit. The priority is a placeholder for the product manager.

## Acceptance Criteria

A push of a 100 MB file succeeds without holding it in memory.

