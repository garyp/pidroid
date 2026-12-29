---
id: pid-gt8w
status: open
deps: []
links: []
created: 2026-12-29T20:08:49Z
type: bug
priority: 4
tags: [ui]
---
# Keep the trailing-space marker out of text copied from a review diff

ui/lib/trusted/diff_text.dart adds an invisible U+2060 after the trailing spaces of an added or removed line, so their shade and underline paint. A copied selection includes it. Drop it from the copied text, or paint the spaces another way (architect, 2026-12-29: merge as is and ticket it).

