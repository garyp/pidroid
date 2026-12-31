---
id: pid-8jj4
status: open
deps: []
links: [pid-c5au]
created: 2026-12-29T21:37:47Z
type: task
priority: 3
parent: pid-4lgq
tags: [release-2-8, core, limits]
---
# Remove own code's size caps once its overlay, import and tree walk stream

Owner decision 40. The reviewed-change design's limits amendment (docs/superpowers/specs/2026-12-28-reviewed-change-design.md, item 7; review in docs/superpowers/references/2026-12-29-reviewed-change-limits-amendment-review.md, finding 5) keeps today's size caps for own-code changes (128 files, 512 KiB each, 4 MiB in all; core jsbuild/overlay.rs; limits audit row 14 of the git section) because overlays, trees and diffs are held in memory. Make the overlay, the import into js/git and the tree walk stream, then remove the caps. Until then, update that row of docs/superpowers/references/2026-12-29-limits-audit.md to give this reason and name this ticket.

## Acceptance Criteria

An own-code change larger than today's caps can be proposed, reviewed and installed on an emulator with memory flat; the audit row is updated.


## Notes

**2026-12-29**

When own code's caps go, so does the converter's exemption for builds with a bounded input (`BundleInput::bounded`
in core convert.rs; packages design, limits amendment): own code of any size is then limited to the free memory like
any other build, so its estimate and floor (the base tree needs 384 to 448 MiB of the limit) have to hold on an
ordinary phone.
