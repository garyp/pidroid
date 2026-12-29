---
id: pid-im2s
status: open
deps: []
links: [pid-c5au]
created: 2026-12-29T21:37:47Z
type: bug
priority: 3
tags: [release-2-7, core, limits]
---
# A failed own-code proposal leaves objects in js/git that nothing prunes

From the fresh review of the reviewed-change limits amendment (docs/superpowers/references/2026-12-29-reviewed-change-limits-amendment-review.md, finding 6; design item 7). Importing a proposal writes loose objects into js/git; when the proposal fails or is dismissed nothing prunes them, up to 64 MiB for a failing proposal, and backups then carry them. Fix by a scratch store promoted on Install, or by safe pruning.

## Acceptance Criteria

After a failed and a dismissed own-code proposal, js/git is no larger than before, on an emulator or in a core test.

