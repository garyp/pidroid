---
id: pid-n1aq
status: open
deps: []
links: []
created: 2026-12-30T00:43:02Z
type: bug
priority: 3
tags: [ui, core]
---
# Show a waiting call's argument summary when its row is not in the window

Scrolled back in a long conversation, a tool call waiting for approval is drawn from its live slot alone (ui/lib/conversation/conversation_page.dart, below Load later). UiSlot carries no arguments, so the row shows the tool's name with no argument summary and no chevron ("Write file" instead of "Write file /files/notes.md"); the approval card under it names the path or URL. Needs the arguments (capped) on the slot or another way to read them: a bridge type change. Found on an emulator run of PR 429 (pid-9yue).

