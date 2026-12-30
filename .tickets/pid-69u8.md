---
id: pid-69u8
status: open
deps: []
links: [pid-vzsn]
created: 2026-12-30T07:22:34Z
type: task
priority: 3
tags: [core, ui, ux]
---
# Paged diff: keep chunk heights right on rotation and measure its sizes on a phone

Left open by pid-vzsn. The chunk heights the diff screen remembers (ui/lib/trusted/diff_screen.dart, DiffList) go stale when the screen is rotated or the text size changes (note of 2026-12-30). The row and chunk sizes and the memory share of core/pidroid-core/src/review/diff.rs are not measured on a phone (architect, PR 438). The same screen reads skill text.

