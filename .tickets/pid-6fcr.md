---
id: pid-6fcr
status: open
deps: []
links: [pid-qeor]
created: 2026-12-29T16:19:30Z
type: task
priority: 4
parent: pid-4lgq
tags: [limits, runtime-js, ui]
---
# Let a search of past conversations go on past its budget

pidroid:conversations search stops at 16 M characters (runtime-js/src/pidroid/conversations.ts SEARCH_BUDGET_CHARS) and says older text was not searched, with no way to continue; shared by the Chats list and the assistant's tool. Limits audit, files row 26. A cursor, or an SQLite FTS index. See pid-u94w for images in the budget.

