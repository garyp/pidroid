---
id: pid-0ec5
status: in_progress
deps: [pid-40lr]
links: [pid-xc34]
created: 2026-12-18T15:03:36Z
type: feature
priority: 2
parent: pid-2jly
tags: [ui, ux, owner-observations, conversation-and-approvals]
---
# Add a full-screen conversation list with search

Owner request (2026-12-18): "Currently, there's no full-screen view of the conversation list. It's only in the sidebar where I see only the first two or three words of each conversation title. Also, the search is inside the sidebar, which similarly makes it hard to view the results. There should be a view, probably under the chats entry in the sidebar. Instead of taking me into the last chat immediately, it should first take me to the list of chats, but the implementer can figure out the best approach. Basically, I want a full-screen view somewhere that shows me the list of chats that I can search through."

Today the only list is the drawer: one-line ellipsized titles and a client-side title filter (ui/lib/shell_drawer.dart). The Chat destination opens the last conversation; there is no list page (ui/lib/conversation/conversation_list_page.dart holds only helpers).

Wanted: a full-screen conversation list somewhere reachable from the sidebar, showing full titles and a search field, where tapping a row opens that conversation. The owner suggests the Chats entry leads to the list first rather than the last chat, but leaves the navigation to the implementer. Android back behaviour, New conversation, and whether the drawer keeps its own list and search all need to be settled so there are not two divergent search UIs.

Acceptance: from anywhere the user can reach a full-screen list of all conversations, read each title in full, search it and open a result; the drawer and the list agree.

