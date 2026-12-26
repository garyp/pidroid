---
id: pid-3vtt
status: open
deps: []
links: []
created: 2026-12-26T08:47:37Z
type: bug
priority: 3
tags: [review, core, ui, security]
---
# Extension surface gaps: outside-content marking, spoofable status items, omitted install lines

Cut from docs/release/known-limits.md (owner, 2026-12-26). (1) An installed extension (its calendar tool included) cannot mark what its tools return as outside content, so it reaches the model unmarked. (2) Status items and widgets around the message box can be made to look like another extension's. (3) Lines an install card leaves out cannot be read anywhere in the app. Related: pid-uh8i (hooks on the install card), pid-h08p (sendUserMessage bubbles).

