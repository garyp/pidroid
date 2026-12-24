---
id: pid-mx7t
status: in_progress
deps: []
links: []
created: 2026-12-19T13:58:14Z
type: bug
priority: 2
parent: pid-40lr
tags: [ui, ux, owner-observations, daily-reliability]
---
# Rename is hidden behind a long press; tapping the conversation title does nothing

Owner report (2026-12-18): "There's no way to rename conversations. I would have expected tapping on the title would let me rename it."

Renaming does exist, but only behind a long press on a conversation row in the drawer (conversationActions in ui/lib/conversation/conversation_list_page.dart, which opens the Rename/Pin sheet and calls Gateway.setConversationMeta). Nothing in the open conversation offers it: the app bar title is plain text (shell.dart, _title -> ConversationTitle) and tapping it does nothing. The feature is effectively undiscoverable.

Wanted: tapping the conversation title renames it (inline editing or a dialog), and the Rename action is also reachable somewhere visible rather than only on long press. The new title should appear at once in the app bar and the conversation list, and Rust's refusal message should be shown for an empty or too-long title. If the full-screen conversation list (pid-0ec5) lands, its rows should offer rename too.

Acceptance: tapping the title of an open conversation lets the user rename it; the new title appears in the app bar and the list without a reload; invalid input shows Rust's message; rename remains reachable from the conversation list.
