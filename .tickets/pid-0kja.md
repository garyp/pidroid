---
id: pid-0kja
status: open
deps: []
links: []
created: 2026-12-28T15:40:26Z
type: bug
priority: 2
tags: [runtime-js, review]
---
# read_conversation can pass 50 KB in non-Latin text and lose its 'more follows' note

A 20,000-character page (runtime-js/src/builtins/past-conversations/index.ts) can exceed Durable's 50 KB output limit, cutting the page end and the note. Found by reading during pid-hep8; not reproduced.

