---
id: pid-7byu
status: open
deps: []
links: []
created: 2026-12-30T06:07:47Z
type: bug
priority: 3
tags: [ui, limits]
---
# Copy the whole of a long message from the Full text page

The Full text page builds only the blocks of text near the screen (ui/lib/conversation/joined_blocks.dart), and a selection holds only what is built: Select all, then Copy, gives a part of a long message without saying so. Rotating the phone also moves the reader's place, since the blocks are cut again for the new width and the scroll offset is kept in pixels. Found in the review of pid-9yue.

## Acceptance Criteria

The whole text of a long message can be copied, or the page says what Copy leaves out; a width change keeps the reader's place.

